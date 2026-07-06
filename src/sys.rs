// Data collection + enrichment. All facts come from shelling out to the
// system tools that already know the answers: ps, lsof, sysctl, vm_stat, git.
// No dependencies, on purpose.

use std::collections::{HashMap, HashSet};
use std::process::Command;

// ---- small helpers --------------------------------------------------------

fn run(cmd: &str, args: &[&str]) -> String {
    Command::new(cmd)
        .args(args)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// JSON-escape a string value (no external json crate).
pub(crate) fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// Parse ps etime ([[dd-]hh:]mm:ss) into seconds.
fn etime_secs(e: &str) -> u64 {
    let (days, rest) = match e.split_once('-') {
        Some((d, r)) => (d.parse::<u64>().unwrap_or(0), r),
        None => (0, e),
    };
    let parts: Vec<u64> = rest.split(':').map(|p| p.parse().unwrap_or(0)).collect();
    let (h, m, s) = match parts.as_slice() {
        [h, m, s] => (*h, *m, *s),
        [m, s] => (0, *m, *s),
        [s] => (0, 0, *s),
        _ => (0, 0, 0),
    };
    days * 86400 + h * 3600 + m * 60 + s
}

/// Human app/group name from a comm (executable) path.
fn group_name(comm: &str) -> String {
    if let Some(i) = comm.find(".app/") {
        // ".../Google Chrome.app/..." -> "Google Chrome"
        if let Some(name) = comm[..i].rsplit('/').next() {
            return name.to_string();
        }
    }
    comm.rsplit('/').next().unwrap_or(comm).to_string()
}

// ---- process model --------------------------------------------------------

struct Proc {
    pid: i32,
    ppid: i32,
    rss_kb: u64,
    etime_s: u64,
    group: String,
    cmd: String,
}

/// Parse "pid ppid rss etime <comm...>" collapsing whitespace runs.
/// Returns (pid, ppid, rss_kb, etime_secs, comm).
fn take4(line: &str) -> Option<(i32, i32, u64, u64, &str)> {
    let mut rest = line.trim_start();
    let mut f = ["", "", "", ""];
    for slot in f.iter_mut() {
        rest = rest.trim_start();
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        *slot = &rest[..end];
        rest = &rest[end..];
    }
    Some((
        f[0].parse().ok()?,
        f[1].parse().unwrap_or(0),
        f[2].parse().unwrap_or(0),
        etime_secs(f[3]),
        rest.trim(),
    ))
}

fn procs() -> Vec<Proc> {
    // comm gives the clean executable path (good app names);
    // command gives full args (needed for port/build detection).
    let comm_out = run("ps", &["-axww", "-o", "pid=,ppid=,rss=,etime=,comm="]);
    let cmd_out = run("ps", &["-axww", "-o", "pid=,command="]);

    let mut cmds: HashMap<i32, String> = HashMap::new();
    for line in cmd_out.lines() {
        let line = line.trim_start();
        if let Some((pid, rest)) = line.split_once(char::is_whitespace) {
            if let Ok(p) = pid.parse() {
                cmds.insert(p, rest.trim().to_string());
            }
        }
    }

    let mut out = Vec::new();
    for line in comm_out.lines() {
        // ps pads columns with runs of spaces, so split on whitespace *runs*
        // for the 4 fixed fields; the remainder (comm) may itself contain spaces.
        let (pid, ppid, rss_kb, etime_s, comm) = match take4(line) {
            Some(t) => t,
            None => continue,
        };
        out.push(Proc {
            pid,
            ppid,
            rss_kb,
            etime_s,
            group: group_name(comm),
            cmd: cmds.get(&pid).cloned().unwrap_or_else(|| comm.to_string()),
        });
    }
    out
}

// ---- lsof enrichment (listening ports, cwd) -------------------------------

/// pid -> ports it is LISTENing on.
fn listen_ports() -> HashMap<i32, Vec<u16>> {
    let out = run("lsof", &["-nP", "-iTCP", "-sTCP:LISTEN", "-Fpn"]);
    let mut map: HashMap<i32, Vec<u16>> = HashMap::new();
    let mut cur = 0i32;
    for line in out.lines() {
        match line.as_bytes().first() {
            Some(b'p') => cur = line[1..].parse().unwrap_or(0),
            Some(b'n') => {
                if let Some(port) = line.rsplit(':').next().and_then(|p| p.parse::<u16>().ok()) {
                    map.entry(cur).or_default().push(port);
                }
            }
            _ => {}
        }
    }
    map
}

/// pid -> current working directory.
fn cwds() -> HashMap<i32, String> {
    let out = run("lsof", &["-d", "cwd", "-Fpn"]);
    let mut map = HashMap::new();
    let mut cur = 0i32;
    for line in out.lines() {
        match line.as_bytes().first() {
            Some(b'p') => cur = line[1..].parse().unwrap_or(0),
            Some(b'n') => {
                map.insert(cur, line[1..].to_string());
            }
            _ => {}
        }
    }
    map
}

/// Resolve the git branch for a directory, cached per dir.
fn branch_of(dir: &str, cache: &mut HashMap<String, String>) -> String {
    if let Some(b) = cache.get(dir) {
        return b.clone();
    }
    let b = run("git", &["-C", dir, "rev-parse", "--abbrev-ref", "HEAD"])
        .trim()
        .to_string();
    cache.insert(dir.to_string(), b.clone());
    b
}

// ---- memory ---------------------------------------------------------------

fn sysctl_num(key: &str) -> u64 {
    run("sysctl", &["-n", key]).trim().parse().unwrap_or(0)
}

/// Returns (swap_used, swap_total, phys_ram, wired, compressor, free) in bytes.
fn memory() -> (u64, u64, u64, u64, u64, u64) {
    let phys = sysctl_num("hw.memsize");

    // vm.swapusage: "total = 23552.00M  used = 22677.75M  free = 874.25M"
    let swap = run("sysctl", &["-n", "vm.swapusage"]);
    let mb = |label: &str| -> u64 {
        swap.split(label)
            .nth(1)
            .and_then(|s| s.trim().split(char::is_whitespace).next())
            .map(|s| s.trim_end_matches('M'))
            .and_then(|s| s.parse::<f64>().ok())
            .map(|m| (m * 1_048_576.0) as u64)
            .unwrap_or(0)
    };
    let swap_total = mb("total =");
    let swap_used = mb("used =");

    // vm_stat for wired + compressor. Page size varies (16K on Apple Silicon).
    let vm = run("vm_stat", &[]);
    let page = vm
        .split("page size of")
        .nth(1)
        .and_then(|s| s.trim().split(char::is_whitespace).next())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(16384);
    let pages = |label: &str| -> u64 {
        vm.lines()
            .find(|l| l.contains(label))
            .and_then(|l| l.rsplit(char::is_whitespace).next())
            .map(|s| s.trim_end_matches('.'))
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0)
            * page
    };
    let wired = pages("wired down");
    let compressor = pages("occupied by compressor");
    let free = pages("Pages free");

    (swap_used, swap_total, phys, wired, compressor, free)
}

// ---- tree helpers ---------------------------------------------------------

fn children_map(procs: &[Proc]) -> HashMap<i32, Vec<i32>> {
    let mut m: HashMap<i32, Vec<i32>> = HashMap::new();
    for p in procs {
        m.entry(p.ppid).or_default().push(p.pid);
    }
    m
}

fn descendants(root: i32, kids: &HashMap<i32, Vec<i32>>) -> Vec<i32> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(p) = stack.pop() {
        if let Some(cs) = kids.get(&p) {
            for &c in cs {
                out.push(c);
                stack.push(c);
            }
        }
    }
    out
}

// A build/commit marker means "do not offer this as reapable".
fn is_busy_cmd(cmd: &str) -> bool {
    const MARKERS: [&str; 6] = ["tsc", "eslint", "git commit", "next build", "prisma", "vitest"];
    MARKERS.iter().any(|m| cmd.contains(m))
}

// ---- snapshot -------------------------------------------------------------

pub fn snapshot_json() -> String {
    let ps = procs();
    let ports = listen_ports();
    let cwd = cwds();
    let kids = children_map(&ps);
    let by_pid: HashMap<i32, &Proc> = ps.iter().map(|p| (p.pid, p)).collect();
    let mut branch_cache: HashMap<String, String> = HashMap::new();

    // -- dev servers: the `next-server` process is the unit that holds a port.
    let mut servers = Vec::new();
    let mut dead_server_roots = Vec::new();
    for p in &ps {
        if !p.cmd.contains("next-server") {
            continue;
        }
        let held = ports.get(&p.pid).cloned().unwrap_or_default();
        let listening = !held.is_empty();

        // Intended port: from this proc or an ancestor's `-p N` / `--port N`.
        let mut port = held.first().copied().unwrap_or(0);
        if port == 0 {
            let mut cur = p.pid;
            for _ in 0..6 {
                if let Some(pr) = by_pid.get(&cur) {
                    if let Some(v) = parse_port(&pr.cmd) {
                        port = v;
                        break;
                    }
                    cur = pr.ppid;
                } else {
                    break;
                }
            }
            if port == 0 {
                port = 3000;
            }
        }

        // Root of the launcher chain (npm exec / node next dev) for tree-kill.
        let mut root = p.pid;
        let mut cur = p.pid;
        for _ in 0..6 {
            let par = by_pid.get(&cur).map(|pr| pr.ppid).unwrap_or(1);
            match by_pid.get(&par) {
                Some(pr) if is_launcher(&pr.cmd) => {
                    root = par;
                    cur = par;
                }
                _ => break,
            }
        }

        let dir = cwd.get(&p.pid).cloned().unwrap_or_default();
        let worktree = dir.rsplit('/').next().unwrap_or("").to_string();
        let branch = if dir.is_empty() {
            String::new()
        } else {
            branch_of(&dir, &mut branch_cache)
        };

        if !listening {
            dead_server_roots.push((root, format!("{} :{}", worktree, port)));
        }
        servers.push(format!(
            "{{\"pid\":{},\"root\":{},\"port\":{},\"listening\":{},\"worktree\":\"{}\",\"branch\":\"{}\",\"uptime_s\":{},\"rss_kb\":{}}}",
            p.pid, root, port, listening, esc(&worktree), esc(&branch), p.etime_s, p.rss_kb
        ));
    }

    // -- intent: leaked waiter shells (until ... grep), safe residue.
    let waiters: Vec<i32> = ps
        .iter()
        .filter(|p| p.cmd.contains("until") && p.cmd.contains("grep"))
        .map(|p| p.pid)
        .collect();

    // -- intent: claude sessions with NO active build descendant (advisory).
    let mut claude_idle: Vec<(i32, u64)> = ps
        .iter()
        .filter(|p| p.group == "claude")
        .filter(|p| {
            !descendants(p.pid, &kids)
                .iter()
                .any(|d| by_pid.get(d).map(|c| is_busy_cmd(&c.cmd)).unwrap_or(false))
        })
        .map(|p| (p.pid, p.etime_s))
        .collect();
    claude_idle.sort_by(|a, b| b.1.cmp(&a.1));

    // -- all processes, trimmed, for client-side grouping/expansion.
    // `role` is a cheap label parsed from the full command (Chromium/Electron
    // helper type) so near-identical rows are distinguishable at a glance.
    let procs_json: Vec<String> = ps
        .iter()
        .map(|p| {
            let short: String = p.cmd.chars().take(140).collect();
            format!(
                "{{\"pid\":{},\"ppid\":{},\"rss_kb\":{},\"uptime_s\":{},\"group\":\"{}\",\"role\":\"{}\",\"cmd\":\"{}\"}}",
                p.pid, p.ppid, p.rss_kb, p.etime_s, esc(&p.group), esc(&role_of(&p.cmd)), esc(&short)
            )
        })
        .collect();

    let (swap_used, swap_total, phys, wired, compressor, free) = memory();

    let dead_json: Vec<String> = dead_server_roots
        .iter()
        .map(|(pid, label)| format!("{{\"root\":{},\"label\":\"{}\"}}", pid, esc(label)))
        .collect();
    let idle_pids: Vec<String> = claude_idle.iter().map(|(p, _)| p.to_string()).collect();

    format!(
        "{{\"mem\":{{\"swap_used\":{},\"swap_total\":{},\"phys\":{},\"wired\":{},\"compressor\":{},\"free\":{}}},\
\"servers\":[{}],\
\"intents\":{{\"dead_servers\":[{}],\"waiter_shells\":[{}],\"claude_idle\":{{\"count\":{},\"pids\":[{}]}}}},\
\"procs\":[{}]}}",
        swap_used, swap_total, phys, wired, compressor, free,
        servers.join(","),
        dead_json.join(","),
        waiters.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(","),
        claude_idle.len(),
        idle_pids.join(","),
        procs_json.join(",")
    )
}

fn parse_port(cmd: &str) -> Option<u16> {
    let toks: Vec<&str> = cmd.split(char::is_whitespace).collect();
    for (i, t) in toks.iter().enumerate() {
        if *t == "-p" || *t == "--port" {
            if let Some(v) = toks.get(i + 1).and_then(|s| s.parse().ok()) {
                return Some(v);
            }
        }
        if let Some(v) = t.strip_prefix("--port=").and_then(|s| s.parse().ok()) {
            return Some(v);
        }
    }
    None
}

fn is_launcher(cmd: &str) -> bool {
    cmd.contains("npm exec")
        || cmd.contains("next dev")
        || cmd.contains("next-server")
        || cmd.contains("/node ")
        || cmd.ends_with("/node")
}

/// Cheap helper role from a Chromium/Electron command line (renderer, gpu,
/// utility:network, extension, ...). Empty for non-multiprocess apps.
fn role_of(cmd: &str) -> String {
    if let Some(i) = cmd.find("--type=") {
        let t = cmd[i + 7..].split_whitespace().next().unwrap_or("");
        if t == "utility" {
            if let Some(j) = cmd.find("--utility-sub-type=") {
                let s = cmd[j + 19..].split_whitespace().next().unwrap_or("");
                // network.mojom.NetworkService -> network
                return format!("utility:{}", s.split('.').next().unwrap_or(s));
            }
            return "utility".into();
        }
        return t.replace("-process", "");
    }
    if cmd.contains("--extension-process") {
        return "extension".into();
    }
    String::new()
}

// ---- on-demand per-process detail -----------------------------------------

fn truncate(s: &str, n: usize) -> String {
    let t: String = s.chars().take(n).collect();
    if s.chars().count() > n { format!("{t}...") } else { t }
}

/// Best-effort reverse DNS via dig (short timeout; falls back to the IP).
fn reverse_dns(ip: &str) -> String {
    let out = run("dig", &["+short", "+time=1", "+tries=1", "-x", ip]);
    out.lines()
        .next()
        .map(|s| s.trim_end_matches('.').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| ip.to_string())
}

/// Rich detail for ONE process: full command, telling env vars, live network
/// peers (the "which site" signal for browsers), cwd, and the parent chain.
/// Expensive, so only called when the user opens a specific process.
pub fn detail_json(pid: i32) -> String {
    let ps = procs();
    let by_pid: HashMap<i32, &Proc> = ps.iter().map(|p| (p.pid, p)).collect();

    let full = run("ps", &["-p", &pid.to_string(), "-o", "command="])
        .trim()
        .to_string();

    // Telling env vars (workspace/project/port hints) from `ps -Eww`.
    let interesting = |k: &str| {
        matches!(
            k,
            "PWD" | "CURSOR_WORKSPACE_LABEL" | "CURSOR_LAYOUT" | "NODE_ENV"
                | "PORT" | "npm_lifecycle_event"
        ) || k.starts_with("VSCODE_")
            || k.starts_with("CURSOR_WORKSPACE")
    };
    let env_raw = run("ps", &["-Eww", "-p", &pid.to_string(), "-o", "command="]);
    let mut envs: Vec<String> = Vec::new();
    for tok in env_raw.split_whitespace() {
        if let Some((k, _)) = tok.split_once('=') {
            if interesting(k) && !envs.iter().any(|e| e.contains(&format!("{k}="))) {
                envs.push(format!("\"{}\"", esc(&truncate(tok, 90))));
            }
        }
    }

    // Live network peers: established remote endpoints this pid holds open.
    let lo = run("lsof", &["-nP", "-i", "-a", "-p", &pid.to_string()]);
    let mut ips: Vec<String> = Vec::new();
    for line in lo.lines() {
        if let Some(idx) = line.find("->") {
            let ep = line[idx + 2..].split_whitespace().next().unwrap_or("");
            // strip :port (handle [ipv6]:port and ipv4:port)
            let host = if let Some(b) = ep.strip_prefix('[') {
                b.split(']').next().unwrap_or(b).to_string()
            } else {
                ep.rsplit_once(':').map(|(h, _)| h).unwrap_or(ep).to_string()
            };
            if !host.is_empty() && host != "*" && !ips.contains(&host) {
                ips.push(host);
            }
        }
    }
    ips.truncate(8);
    let peers: Vec<String> = ips
        .iter()
        .map(|ip| {
            let name = reverse_dns(ip); // dig -x handles v4 and v6; falls back to the IP
            format!("{{\"ip\":\"{}\",\"host\":\"{}\"}}", esc(ip), esc(&name))
        })
        .collect();

    // Parent chain, up to 5 levels.
    let mut chain = Vec::new();
    let mut cur = by_pid.get(&pid).map(|p| p.ppid).unwrap_or(0);
    for _ in 0..5 {
        match by_pid.get(&cur) {
            Some(p) => {
                chain.push(format!("{{\"pid\":{},\"name\":\"{}\"}}", p.pid, esc(&p.group)));
                if p.ppid <= 1 { break; }
                cur = p.ppid;
            }
            None => break,
        }
    }

    format!(
        "{{\"pid\":{},\"cmd\":\"{}\",\"env\":[{}],\"peers\":[{}],\"parents\":[{}]}}",
        pid,
        esc(&full),
        envs.join(","),
        peers.join(","),
        chain.join(",")
    )
}

// ---- operator context -----------------------------------------------------

/// Compact plain-text machine state for the operator LLM (small token budget).
pub fn context_summary() -> String {
    let ps = procs();
    let ports = listen_ports();
    let cwd = cwds();
    let (su, st, phys, wired, comp, free) = memory();
    let gb = |b: u64| format!("{:.1}G", b as f64 / 1_073_741_824.0);

    let mut groups: HashMap<String, (u64, usize)> = HashMap::new();
    for p in &ps {
        let e = groups.entry(p.group.clone()).or_insert((0, 0));
        e.0 += p.rss_kb;
        e.1 += 1;
    }
    let mut arr: Vec<(String, (u64, usize))> = groups.into_iter().collect();
    arr.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
    let top: Vec<String> = arr
        .iter()
        .take(12)
        .map(|(n, (rss, c))| format!("  {} x{}  {:.2}G", n, c, *rss as f64 / 1_048_576.0))
        .collect();

    let mut servers = Vec::new();
    for p in &ps {
        if p.cmd.contains("next-server") {
            let held = ports.get(&p.pid).cloned().unwrap_or_default();
            let dir = cwd.get(&p.pid).cloned().unwrap_or_default();
            let wt = dir.rsplit('/').next().unwrap_or("");
            servers.push(format!(
                "  pid {} port {} {} worktree={}",
                p.pid,
                held.first().copied().unwrap_or(0),
                if held.is_empty() { "DEAD(not listening)" } else { "listening" },
                wt
            ));
        }
    }

    let swap_pct = if st > 0 { su * 100 / st } else { 0 };
    format!(
        "MEMORY: swap {}/{} ({}% used), physical RAM {}, compressed {}, wired {}, free {}\n\
         PROCESSES: {} total\n\
         TOP APPS BY RAM:\n{}\n\
         DEV SERVERS:\n{}",
        gb(su), gb(st), swap_pct, gb(phys), gb(comp), gb(wired), gb(free),
        ps.len(),
        if top.is_empty() { "  (none)".into() } else { top.join("\n") },
        if servers.is_empty() { "  (none)".into() } else { servers.join("\n") }
    )
}

// ---- browser tabs (the real "which website" source) -----------------------
//
// The OS cannot map a Chrome renderer to a tab URL (all network flows through
// one NetworkService process). The browsers themselves CAN list their tabs via
// AppleScript, so this is the honest source of open URLs. `... is running`
// never launches an app, so idle browsers are skipped. The first call triggers
// a one-time macOS Automation permission prompt; if denied, osascript writes to
// stderr and we return no tabs for that browser (graceful).

fn tab_script(app: &str, title_prop: &str) -> String {
    format!(
        "if application \"{app}\" is running then\n\
         tell application \"{app}\"\n\
         set o to \"\"\n\
         repeat with w in windows\n\
         repeat with t in tabs of w\n\
         try\n\
         set o to o & \"{app}\" & tab & ({title_prop} of t) & tab & (URL of t) & linefeed\n\
         end try\n\
         end repeat\n\
         end repeat\n\
         return o\n\
         end tell\n\
         end if"
    )
}

pub fn tabs_json() -> String {
    // (app name, tab title property). Chromium family uses `title`; Safari `name`.
    let browsers = [
        ("Google Chrome", "title"),
        ("Brave Browser", "title"),
        ("Arc", "title"),
        ("Microsoft Edge", "title"),
        ("Safari", "name"),
    ];
    let mut entries = Vec::new();
    for (app, title_prop) in browsers {
        let out = run("osascript", &["-e", &tab_script(app, title_prop)]);
        for line in out.lines() {
            let parts: Vec<&str> = line.splitn(3, '\t').collect();
            if parts.len() == 3 && !parts[2].is_empty() {
                entries.push(format!(
                    "{{\"browser\":\"{}\",\"title\":\"{}\",\"url\":\"{}\"}}",
                    esc(parts[0]),
                    esc(&truncate(parts[1], 120)),
                    esc(&truncate(parts[2], 200))
                ));
            }
        }
    }
    format!("{{\"tabs\":[{}]}}", entries.join(","))
}

// ---- kill -----------------------------------------------------------------

/// System processes we refuse to signal regardless of request.
const PROTECTED: [&str; 11] = [
    "kernel_task", "launchd", "WindowServer", "loginwindow", "coreaudiod",
    "mds_stores", "mds", "cfprefsd", "hidd", "powerd", "logind",
];

pub fn kill(pids: &[i32], tree: bool) -> String {
    let ps = procs();
    let by_pid: HashMap<i32, &Proc> = ps.iter().map(|p| (p.pid, p)).collect();
    let kids = children_map(&ps);
    let me = std::process::id() as i32;

    // Expand to trees if requested.
    let mut targets: HashSet<i32> = HashSet::new();
    for &pid in pids {
        targets.insert(pid);
        if tree {
            for d in descendants(pid, &kids) {
                targets.insert(d);
            }
        }
    }

    let mut killed = Vec::new();
    let mut skipped = Vec::new();
    for pid in targets {
        let reason = if pid <= 1 {
            Some("system pid")
        } else if pid == me {
            Some("that's procwatch itself")
        } else {
            match by_pid.get(&pid) {
                None => Some("gone"),
                Some(p) if PROTECTED.contains(&p.group.as_str()) => Some("protected system process"),
                Some(_) => None,
            }
        };
        match reason {
            Some(r) => skipped.push(format!("{{\"pid\":{},\"reason\":\"{}\"}}", pid, esc(r))),
            None => {
                let ok = Command::new("kill")
                    .args(["-TERM", &pid.to_string()])
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
                if ok {
                    killed.push(pid.to_string());
                } else {
                    skipped.push(format!("{{\"pid\":{},\"reason\":\"kill failed\"}}", pid));
                }
            }
        }
    }
    format!(
        "{{\"killed\":[{}],\"skipped\":[{}]}}",
        killed.join(","),
        skipped.join(",")
    )
}
