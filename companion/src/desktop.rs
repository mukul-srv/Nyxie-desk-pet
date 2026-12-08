//! Small, explicit Windows actions used by Nyxie's local helper.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::server::{PendingAction, PendingApproval, SharedRef};
use crate::win::WindowTarget;

const EXCLUDED: &[&str] = &[
    "!**/.git/**",
    "!**/node_modules/**",
    "!**/target/**",
    "!**/.venv/**",
    "!**/venv/**",
    "!**/AppData/**",
    "!**/Windows/**",
    "!**/Program Files/**",
    "!**/Program Files (x86)/**",
    "!**/ProgramData/**",
    "!**/$Recycle.Bin/**",
    "!**/System Volume Information/**",
];

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Ask the Windows shell to open a target as a visible foreground application.
fn shell_open(
    file: &str,
    parameters: Option<&str>,
    description: &str,
) -> Result<(Option<u32>, isize), String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::GetProcessId;
    use windows_sys::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SW_SHOWNORMAL};

    let operation = wide("open");
    let file = wide(file);
    let parameters = parameters.map(wide);
    let owner = unsafe { GetForegroundWindow() };
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.hwnd = owner;
    info.lpVerb = operation.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = parameters.as_ref().map_or(std::ptr::null(), |p| p.as_ptr());
    info.nShow = SW_SHOWNORMAL;
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        return Err(format!("Windows couldn't open {description}."));
    }
    let pid = if info.hProcess.is_null() {
        None
    } else {
        let pid = unsafe { GetProcessId(info.hProcess) };
        unsafe { CloseHandle(info.hProcess) };
        (pid != 0).then_some(pid)
    };
    Ok((pid, owner as isize))
}

/// Wait for the shell-launched target to expose a visible window, then restore
/// and foreground that exact window. This prevents Nyxie from claiming success
/// while an app sits behind the current editor.
fn focus_shell_target(
    pid: Option<u32>,
    exe_hints: &[&str],
    title_hint: Option<&str>,
    previous: isize,
    description: &str,
) -> Result<(), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut last_error = None;
    loop {
        let foreground = unsafe { GetForegroundWindow() } as isize;
        let mut candidates = pid.map(crate::win::windows_for_pid).unwrap_or_default();
        if candidates.is_empty() && !exe_hints.is_empty() {
            for exe in exe_hints {
                candidates.extend(crate::win::windows_for_exe(exe));
            }
        }
        if let Some(needle) = title_hint.filter(|needle| !needle.is_empty()) {
            let needle = needle.to_lowercase();
            let has_matching_candidate = candidates.iter().any(|target| {
                target.title.to_lowercase().contains(&needle)
                    || exe_hints
                        .iter()
                        .any(|exe| target.exe.eq_ignore_ascii_case(exe))
            });
            if !has_matching_candidate {
                candidates.extend(
                    crate::win::visible_windows()
                        .into_iter()
                        .filter(|target| target.title.to_lowercase().contains(&needle)),
                );
            }
        }
        candidates.sort_by_key(|target| {
            let name_matches = title_hint
                .is_some_and(|needle| target.title.to_lowercase().contains(&needle.to_lowercase()))
                || exe_hints
                    .iter()
                    .any(|exe| target.exe.eq_ignore_ascii_case(exe));
            (
                !name_matches,
                target.hwnd != foreground,
                target.hwnd == previous,
            )
        });

        if let Some(target) = candidates.first() {
            match activate(target) {
                Ok(()) => {
                    crate::log(&format!(
                        "desktop foreground confirmed: {} ({})",
                        target.title, target.exe
                    ));
                    return Ok(());
                }
                Err(error) => last_error = Some(error),
            }
        } else if foreground != previous {
            // Protocol handlers and already-running apps may not return a
            // process handle. A changed, visible foreground window is still
            // safe to adopt; no keyboard input is sent by this branch.
            if let Some(target) = crate::win::target_for_hwnd(foreground) {
                if target.exe != "nyxie.exe" {
                    match activate(&target) {
                        Ok(()) => return Ok(()),
                        Err(error) => last_error = Some(error),
                    }
                }
            }
        }

        if Instant::now() >= deadline {
            return Err(last_error.unwrap_or_else(|| {
                format!("Windows opened {description}, but its window did not come to the front.")
            }));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLogicalDrives() -> u32;
    fn GetDriveTypeW(root: *const u16) -> u32;
}

fn search_roots() -> Vec<PathBuf> {
    let system_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let system_root = PathBuf::from(format!("{}\\", system_drive.trim_end_matches('\\')));
    let mut roots = Vec::new();
    let mut add_root = |candidate: PathBuf| {
        if !candidate.is_dir() {
            return;
        }
        let duplicate = roots.iter().any(|root: &PathBuf| {
            root.as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&candidate.as_os_str().to_string_lossy())
        });
        if !duplicate {
            roots.push(candidate);
        }
    };

    // Search the places where Mukul is most likely to keep work first. The
    // whole-drive walk remains the last bounded fallback, so a busy system
    // directory cannot consume the budget before the user's own files.
    if let Some(profile) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
        for folder in ["Desktop", "Documents", "Downloads"] {
            add_root(profile.join(folder));
        }
    }
    if let Ok(executable) = std::env::current_exe() {
        for parent in executable.ancestors().skip(1) {
            if parent.join(".git").exists() {
                add_root(parent.to_path_buf());
                break;
            }
        }
    }
    add_root(PathBuf::from(format!(
        "{}\\Coding",
        system_drive.trim_end_matches('\\')
    )));
    add_root(system_root.clone());

    let logical_drives = unsafe { GetLogicalDrives() };
    for index in 0u32..26 {
        if logical_drives & (1u32 << index) == 0 {
            continue;
        }
        let letter = b'A' + index as u8;
        let root_wide = [letter as u16, b':' as u16, b'\\' as u16, 0];
        // DRIVE_FIXED: skip removable media and network shares so scanning cannot
        // wake an unplugged disk or stall on a remote mount.
        if unsafe { GetDriveTypeW(root_wide.as_ptr()) } != 3 {
            continue;
        }
        let candidate = PathBuf::from(format!("{}:\\", char::from(letter)));
        add_root(candidate);
    }
    roots
}

fn root_deadline(deadline: Instant, roots_left: usize) -> Instant {
    let remaining = deadline.saturating_duration_since(Instant::now());
    Instant::now() + remaining / roots_left.max(1) as u32
}

fn rg_base(content: bool) -> Command {
    let mut cmd = Command::new("rg");
    cmd.args(["--hidden", "--no-ignore", "--no-messages", "--threads", "2"]);
    if content {
        cmd.args([
            "--line-number",
            "--max-count",
            "1",
            "--max-columns",
            "180",
            "--max-columns-preview",
        ]);
    } else {
        cmd.arg("--files");
    }
    for glob in EXCLUDED {
        cmd.arg("--iglob").arg(glob);
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::null());
    cmd
}

fn collect_rg(mut cmd: Command, limit: usize, deadline: Instant) -> Vec<String> {
    let Ok(mut child) = cmd.spawn() else {
        return Vec::new();
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        return Vec::new();
    };
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let mut results = Vec::new();
    while deadline > Instant::now() && results.len() < limit {
        let wait = deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(100));
        match rx.recv_timeout(wait) {
            Ok(line) if !line.trim().is_empty() => results.push(line),
            Ok(_) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    if deadline <= Instant::now() || results.len() >= limit {
        let _ = child.kill();
    }
    let _ = child.wait();
    results
}

fn search_terms(query: &str) -> Vec<String> {
    const STOP: &[&str] = &[
        "a",
        "an",
        "and",
        "about",
        "document",
        "documents",
        "file",
        "files",
        "find",
        "get",
        "me",
        "my",
        "of",
        "on",
        "search",
        "the",
        "this",
        "for",
        "that",
        "where",
    ];
    query
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|word| word.chars().count() >= 2 && !STOP.contains(&word.as_str()))
        .take(8)
        .collect()
}

fn excluded_dir(path: &Path) -> bool {
    const SKIP: &[&str] = &[
        ".git",
        ".venv",
        "venv",
        "target",
        "node_modules",
        "appdata",
        "windows",
        "program files",
        "program files (x86)",
        "programdata",
        "$recycle.bin",
        "system volume information",
        "build",
        "dist",
        "cache",
    ];
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| SKIP.iter().any(|skip| name.eq_ignore_ascii_case(skip)))
}

fn text_file(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "txt"
            | "md"
            | "rst"
            | "csv"
            | "tsv"
            | "json"
            | "jsonl"
            | "yaml"
            | "yml"
            | "toml"
            | "ini"
            | "cfg"
            | "xml"
            | "html"
            | "htm"
            | "css"
            | "js"
            | "ts"
            | "tsx"
            | "jsx"
            | "rs"
            | "py"
            | "go"
            | "java"
            | "c"
            | "cc"
            | "cpp"
            | "h"
            | "hpp"
            | "sql"
            | "log"
            | "ps1"
            | "sh"
    )
}

const MAX_TEXT: u64 = 4 * 1024 * 1024;

fn document_file(path: &Path) -> bool {
    path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| {
        ["pdf", "docx", "xlsx", "pptx"].iter().any(|kind| ext.eq_ignore_ascii_case(kind))
    })
}

fn strip_xml(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len() / 2);
    let mut tag = String::new();
    let mut in_tag = false;
    for ch in xml.chars() {
        match ch {
            '<' => {
                in_tag = true;
                tag.clear();
            }
            '>' => {
                in_tag = false;
                // Runs inside one word are split by tags, so only block ends add space.
                if matches!(tag.as_str(), "/w:p" | "/a:p" | "/si" | "w:tab/" | "w:br/") {
                    out.push('\n');
                }
            }
            _ if in_tag => tag.push(ch),
            _ => out.push(ch),
        }
    }
    out.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&")
}

/// Run a helper, keeping at most MAX_TEXT of its output and killing it at the deadline.
fn bounded_output(mut command: Command, deadline: Instant) -> Option<String> {
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = command.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.take(MAX_TEXT).read_to_end(&mut bytes);
        let _ = tx.send(bytes);
    });
    let bytes = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).ok();
    let _ = child.kill();
    let _ = child.wait();
    bytes.map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// Office files are zip archives that Windows' tar reads; PDFs are parsed in a
/// child process so a malformed one cannot abort the pet.
fn document_text(path: &Path, deadline: Instant) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let part = match ext.as_str() {
        "pdf" => {
            let mut command = Command::new(std::env::current_exe().ok()?);
            command.arg("--extract-text").arg(path);
            return bounded_output(command, deadline);
        }
        "docx" => "word/document.xml",
        "xlsx" => "xl/sharedStrings.xml",
        "pptx" => "ppt/slides/slide*.xml",
        _ => return None,
    };
    let tar = PathBuf::from(std::env::var_os("SystemRoot")?).join(r"System32\tar.exe");
    let mut command = Command::new(tar);
    command.arg("-xOf").arg(path).arg(part);
    bounded_output(command, deadline).map(|xml| strip_xml(&xml))
}

/// Fixed query; the words arrive in an environment variable and are never code.
const INDEX_QUERY: &str = r#"
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[Text.Encoding]::UTF8
$match=($env:NYXIE_TERMS -split ' ' | ForEach-Object { '"' + $_ + '*"' }) -join ' AND '
$home_url='file:' + ($env:USERPROFILE.Replace([string][char]92,'/') -replace "'","''")
$scope=('Documents','Desktop','Downloads' | ForEach-Object { "SCOPE='$home_url/$_'" }) -join ' OR '
$c=New-Object -ComObject ADODB.Connection
$c.Open("Provider=Search.CollatorDSO;Extended Properties='Application=Windows';")
$r=$c.Execute("SELECT TOP 4 System.ItemPathDisplay FROM SystemIndex WHERE ($scope) AND (System.FileExtension='.pdf' OR System.FileExtension='.docx' OR System.FileExtension='.xlsx' OR System.FileExtension='.pptx') AND CONTAINS(*,'$match') ORDER BY System.DateModified DESC")
while(-not $r.EOF){ $r.Fields.Item(0).Value; $r.MoveNext() }
$c.Close()
"#;

/// The Windows Search index covers every indexed file however old, in well under
/// a second. Empty when indexing is off or finds nothing.
fn indexed_documents(terms: &[String], deadline: Instant) -> Vec<String> {
    let words: Vec<&str> = terms.iter().map(String::as_str)
        .filter(|term| !term.is_empty() && term.chars().all(char::is_alphanumeric))
        .collect();
    let Some(root) = std::env::var_os("SystemRoot") else { return Vec::new() };
    if words.is_empty() || words.len() != terms.len() {
        return Vec::new();
    }
    let mut command = Command::new(PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
    // Passed through the environment: command-line quoting would strip the script's quotes.
    command.args(["-NoProfile", "-NonInteractive", "-Command", "Invoke-Expression $env:NYXIE_QUERY"])
        .env("NYXIE_QUERY", INDEX_QUERY)
        .env("NYXIE_TERMS", words.join(" "));
    let listed = bounded_output(command, deadline.min(Instant::now() + Duration::from_secs(6))).unwrap_or_default();
    listed.lines()
        .map(str::trim)
        .map(Path::new)
        .filter(|path| document_file(path) && path.is_file())
        .map(|path| {
            document_text(path, deadline)
                .and_then(|text| snippet_hit(path, &text, terms))
                .unwrap_or_else(|| format!("{}: matched by Windows Search", path.display()))
        })
        .collect()
}

/// Content search over PDF and Office files in the personal folders: the index
/// first, else newest files first, a few at a time, until the deadline.
// shortcut: without the index, old files in large libraries can be missed.
fn search_documents(roots: &[PathBuf], terms: &[String], deadline: Instant, limit: usize) -> Vec<String> {
    let mut dirs: VecDeque<PathBuf> = roots.iter().cloned().collect();
    let mut files = Vec::new();
    while let Some(dir) = dirs.pop_front() {
        if Instant::now() >= deadline || files.len() >= 5000 {
            break;
        }
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                if !excluded_dir(&path) {
                    dirs.push_back(path);
                }
            } else if document_file(&path) {
                if let Some(meta) = entry.metadata().ok().filter(|m| m.len() <= 8 * MAX_TEXT) {
                    files.push((meta.modified().unwrap_or(std::time::UNIX_EPOCH), path));
                }
            }
        }
    }
    files.sort();
    let queue = std::sync::Mutex::new(files);
    let hits = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while Instant::now() < deadline && hits.lock().is_ok_and(|h| h.len() < limit) {
                    let Some((_, path)) = queue.lock().ok().and_then(|mut q| q.pop()) else { break };
                    if let Some(hit) = document_text(&path, deadline).and_then(|text| snippet_hit(&path, &text, terms)) {
                        if let Ok(mut hits) = hits.lock() {
                            hits.push(hit);
                        }
                    }
                }
            });
        }
    });
    hits.into_inner().unwrap_or_default()
}

fn content_hit(path: &Path, terms: &[String]) -> Option<String> {
    if !text_file(path) || std::fs::metadata(path).ok()?.len() > MAX_TEXT {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if bytes.contains(&0) {
        return None;
    }
    snippet_hit(path, &String::from_utf8(bytes).ok()?, terms)
}

fn snippet_hit(path: &Path, contents: &str, terms: &[String]) -> Option<String> {
    let lower = contents.to_lowercase();
    if !terms.iter().all(|term| lower.contains(term)) {
        return None;
    }
    let snippet = contents
        .lines()
        .find(|line| terms.iter().any(|term| line.to_lowercase().contains(term)))
        .unwrap_or("")
        .trim();
    let snippet: String = snippet.chars().take(200).collect();
    Some(format!("{}: {}", path.display(), snippet))
}

/// Bounded local grep fallback for machines where ripgrep is not on PATH.
fn fallback_search(
    root: &Path,
    terms: &[String],
    include_contents: bool,
    deadline: Instant,
    limit: usize,
) -> Vec<String> {
    let mut dirs = vec![root.to_path_buf()];
    let mut names = Vec::new();
    let mut contents = Vec::new();
    let mut scanned = 0usize;
    while let Some(dir) = dirs.pop() {
        if Instant::now() >= deadline || scanned >= 100_000 {
            break;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if Instant::now() >= deadline || scanned >= 100_000 {
                break;
            }
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if !excluded_dir(&path) {
                    dirs.push(path);
                }
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            scanned += 1;
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if !terms.is_empty()
                && terms.iter().all(|term| name.contains(term))
                && names.len() < limit
            {
                names.push(path.display().to_string());
            }
            if include_contents && contents.len() < limit {
                if let Some(hit) = content_hit(&path, terms) {
                    contents.push(hit);
                }
            }
            if names.len() >= limit && (!include_contents || contents.len() >= limit) {
                break;
            }
        }
    }
    contents.extend(names);
    contents.truncate(limit);
    contents
}

/// Search paths by filename, and optionally search readable file contents too.
/// Ripgrep is used when available; a bounded local scanner keeps search usable without it.
pub fn search_files(query: &str, include_contents: bool) -> Result<Vec<String>, String> {
    let query = query.trim();
    if query.chars().count() < 2 || query.chars().count() > 160 {
        return Err("Use a search phrase between 2 and 160 characters.".into());
    }
    let deadline = Instant::now() + Duration::from_secs(8);
    let roots = search_roots();
    crate::log(&format!(
        "local file search roots ({}): {}",
        roots.len(),
        roots
            .iter()
            .map(|root| root.display().to_string())
            .collect::<Vec<_>>()
            .join(" | ")
    ));
    let tokens = search_terms(query);
    if tokens.is_empty() {
        return Err("Add a specific filename or topic to search for.".into());
    }
    let mut out = Vec::new();
    // PDF and Office text is slow to extract, so it runs beside the plain-text search.
    let documents = include_contents.then(|| {
        let personal: Vec<PathBuf> = std::env::var_os("USERPROFILE").map(PathBuf::from).into_iter()
            .flat_map(|home| ["Documents", "Desktop", "Downloads"].map(|folder| home.join(folder)))
            .collect();
        let terms = tokens.clone();
        std::thread::spawn(move || {
            let indexed = indexed_documents(&terms, deadline);
            if indexed.is_empty() { search_documents(&personal, &terms, deadline, 4) } else { indexed }
        })
    });
    let has_rg = Command::new("rg")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status().is_ok_and(|status| status.success());
    if has_rg && include_contents && Instant::now() < deadline {
        let content_deadline = (Instant::now() + Duration::from_secs(4)).min(deadline);
        for (index, root) in roots.iter().enumerate() {
            if out.len() >= 6 || Instant::now() >= content_deadline {
                break;
            }
            let mut contents = rg_base(true);
            contents
                .args(["--fixed-strings", "--ignore-case", "--", query])
                .arg(root);
            out.extend(collect_rg(
                contents,
                6 - out.len(),
                root_deadline(content_deadline, roots.len() - index),
            ));
        }
    }
    if has_rg && !tokens.is_empty() && out.len() < 10 && Instant::now() < deadline {
        let glob = format!("*{}*", tokens.join("*"));
        for (index, root) in roots.iter().enumerate() {
            if out.len() >= 10 || Instant::now() >= deadline {
                break;
            }
            let mut names = rg_base(false);
            names.arg("--iglob").arg(&glob).arg(root);
            out.extend(collect_rg(
                names,
                10 - out.len(),
                root_deadline(deadline, roots.len() - index),
            ));
        }
    }
    // Only when ripgrep found nothing (or is absent): otherwise it lists the same files twice.
    if out.is_empty() && Instant::now() < deadline {
        for (index, root) in roots.iter().enumerate() {
            if out.len() >= 10 || Instant::now() >= deadline {
                break;
            }
            let slice = root_deadline(deadline, roots.len() - index);
            out.extend(fallback_search(
                root,
                &tokens,
                include_contents,
                slice,
                10 - out.len(),
            ));
        }
    }
    if let Some(mut hits) = documents.and_then(|worker| worker.join().ok()) {
        hits.append(&mut out);
        hits.truncate(10);
        out = hits;
    }
    if out.is_empty() {
        return Err("No matching files found before the local search time limit. Try a shorter or more specific phrase.".into());
    }
    Ok(out)
}

fn unsafe_to_open(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "exe"
            | "com"
            | "bat"
            | "cmd"
            | "ps1"
            | "psm1"
            | "vbs"
            | "vbe"
            | "js"
            | "jse"
            | "wsf"
            | "wsh"
            | "hta"
            | "msi"
            | "msp"
            | "reg"
            | "lnk"
            | "scr"
            | "url"
            | "py"
            | "pyw"
            | "jar"
            | "msc"
            | "cpl"
            | "pif"
            | "inf"
            | "scf"
            | "chm"
            | "ahk"
            | "msix"
            | "appx"
            | "application"
            | "appref-ms"
            | "settingcontent-ms"
            | "ws"
            | "wsc"
            | "sh"
    )
}

#[cfg(test)]
#[test]
fn scripts_and_network_paths_are_not_opened_as_documents() {
    for name in ["a.PY", "a.jar", "a.bat", "a.msc"] {
        assert!(unsafe_to_open(Path::new(name)), "{name}");
    }
    assert!(!unsafe_to_open(Path::new("notes.pdf")));
    assert_eq!(strip_xml("<w:p><w:r><w:t>Phy</w:t></w:r><w:t>sics &amp; maths</w:t></w:p>"), "Physics & maths\n");
    assert!(open_file(r"\\host\share\notes.pdf").unwrap_err().contains("network"));
}

pub fn open_file(path: &str) -> Result<String, String> {
    let path = PathBuf::from(path.trim());
    // Checked before touching the disk: probing a UNC path sends Windows credentials.
    let raw = path.to_string_lossy();
    if raw.starts_with(r"\\") || raw.starts_with("//") {
        return Err("I don't open files from network paths.".into());
    }
    if path.is_dir() {
        return open_directory(&path);
    }
    if !path.is_file() {
        return Err("I couldn't find that file. Ask me to search for it first.".into());
    }
    // The resolved name: Windows ignores trailing dots, so "x.bat." is a .bat.
    let resolved = std::fs::canonicalize(&path).map_err(|_| "I couldn't verify that file.")?;
    if unsafe_to_open(&resolved) {
        return Err("That file type can run code. I won't launch it as a document.".into());
    }
    let (pid, previous) = shell_open(&path.to_string_lossy(), None, "the file")?;
    let title_hint = path.file_stem().and_then(|name| name.to_str());
    focus_shell_target(pid, &[], title_hint, previous, "the file")?;
    Ok(format!("opened {}", path.display()))
}

/// Explorer's folder windows (not the taskbar or desktop).
fn folder_windows() -> Vec<WindowTarget> {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW;
    crate::win::windows_for_exe("explorer.exe").into_iter().filter(|target| {
        let mut class = [0_u16; 32];
        let len = unsafe { GetClassNameW(target.hwnd as _, class.as_mut_ptr(), class.len() as i32) };
        len > 0 && String::from_utf16_lossy(&class[..len as usize]) == "CabinetWClass"
    }).collect()
}

fn open_directory(path: &Path) -> Result<String, String> {
    // The trailing separator stops the shell from running a sibling "name.exe" or "name.bat".
    let mut target = path.to_string_lossy().into_owned();
    if !target.ends_with(['\\', '/']) {
        target.push('\\');
    }
    shell_open(&target, None, "the folder")?;
    let name = path.file_name().map_or_else(|| target.clone(), |n| n.to_string_lossy().into_owned());
    let needle = name.to_lowercase();
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(window) = folder_windows().into_iter().find(|w| w.title.to_lowercase().contains(&needle)) {
            if activate(&window).is_ok() {
                return Ok(format!("opened the {name} folder"));
            }
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    Ok(format!("asked Explorer to open {}, but couldn't confirm it is in front", path.display()))
}

fn find_folders(roots: &[PathBuf], name: &str, deadline: Instant) -> Vec<PathBuf> {
    let needle = name.to_lowercase();
    let mut queue: VecDeque<(PathBuf, u8)> = roots.iter().map(|root| (root.clone(), 0)).collect();
    let mut found: Vec<PathBuf> = Vec::new();
    while let Some((dir, depth)) = queue.pop_front() {
        if Instant::now() >= deadline || found.len() >= 6 {
            break;
        }
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) || excluded_dir(&entry.path()) {
                continue;
            }
            let path = entry.path();
            if entry.file_name().to_string_lossy().to_lowercase() == needle && !found.contains(&path) {
                found.push(path.clone());
            }
            if depth < 3 {
                queue.push_back((path, depth + 1));
            }
        }
    }
    found
}

/// "Downloads", a folder name, or a full path.
pub fn open_folder(query: &str) -> Result<String, String> {
    let query = query.trim().trim_matches(['"', '\'']).trim_end_matches(['.', '!', '?']);
    if query.is_empty() || query.chars().count() > 200 {
        return Err("Tell me which folder to open.".into());
    }
    if Path::new(query).is_absolute() || query.starts_with(r"\\") {
        if Path::new(query).is_file() {
            return Err("That path is a file, not a folder.".into());
        }
        return open_file(query);
    }
    let profile = std::env::var_os("USERPROFILE").map(PathBuf::from)
        .ok_or("I couldn't find your user folder.")?;
    for known in ["Desktop", "Documents", "Downloads", "Pictures", "Music", "Videos"] {
        if query.eq_ignore_ascii_case(known) && profile.join(known).is_dir() {
            return open_directory(&profile.join(known));
        }
    }
    let mut roots: Vec<PathBuf> = ["Desktop", "Documents", "Downloads"].iter().map(|f| profile.join(f)).collect();
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    roots.push(PathBuf::from(format!("{drive}\\Coding")));
    roots.push(profile);
    let found = find_folders(&roots, query, Instant::now() + Duration::from_secs(4));
    match found.as_slice() {
        [] => Err(format!("I couldn't find a folder called {query}. Give me its full path.")),
        [only] => open_directory(only),
        many => Err(format!(
            "I found more than one {query} folder. Tell me the full path:\n{}",
            many.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n")
        )),
    }
}

/// Type into the app that was just brought to the front, only into a normal text control.
pub fn type_into_focused_control(text: &str) -> Result<String, String> {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationValuePattern, UIA_DocumentControlTypeId,
        UIA_EditControlTypeId, UIA_ValuePatternId,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    let text = text.trim();
    if text.is_empty() || text.chars().count() > 900 || text.chars().any(char::is_control) {
        return Err("Give me one line of text under 900 characters to type.".into());
    }
    let target = crate::win::target_for_hwnd(unsafe { GetForegroundWindow() } as isize)
        .filter(|target| !target.exe.eq_ignore_ascii_case("nyxie.exe"))
        .ok_or("I couldn't see an app window in front to type into.")?;
    if matches!(target.exe.to_ascii_lowercase().as_str(), "claude.exe" | "codex.exe") {
        return Err("I only write to Claude when you say “tell Claude”.".into());
    }
    let _com = ComApartment::enter().map_err(|_| "Windows UI Automation couldn't initialize.")?;
    let automation: IUIAutomation = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
        .map_err(|_| "Windows UI Automation is unavailable.")?;
    // A freshly opened app can take a moment to focus its editor.
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let editable = unsafe { automation.GetFocusedElement() }.ok().is_some_and(|element| {
            unsafe { element.CurrentControlType() }
                .is_ok_and(|kind| kind == UIA_EditControlTypeId || kind == UIA_DocumentControlTypeId)
                && unsafe { element.CurrentIsPassword() }.is_ok_and(|secret| secret.0 == 0)
                // A web page body is also a "document"; keys there would trigger shortcuts.
                && unsafe { element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) }
                    .map_or(true, |value| unsafe { value.CurrentIsReadOnly() }.is_ok_and(|ro| ro.0 == 0))
        });
        if editable {
            break;
        }
        if Instant::now() >= deadline {
            return Err(format!("{} has no focused text box I can verify, so I didn't type. Click into one and ask me to type in the current window.", target.title));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if !target_is_foreground(&target, false) {
        return Err("The app moved out of the foreground before I could type.".into());
    }
    send_unicode_text(text, &target)?;
    Ok(format!("typed the text in {} without sending it", target.title))
}

/// "type hello": into the app the user was using.
pub fn type_into_current_app(shared: &SharedRef, text: &str) -> Result<String, String> {
    let target = shared.lock().map_err(|_| "Nyxie's state is busy")?.live.last_foreground.clone()
        .ok_or("I don't have an app window to type into yet.")?;
    activate(&target)?;
    type_into_focused_control(text)
}

pub fn open_app_and_type(app: &str, text: &str) -> Result<String, String> {
    let opened = open_app(app)?;
    type_into_focused_control(text).map(|typed| format!("{opened} and {typed}"))
}

/// After a WhatsApp draft opens, hold an Enter press until the user says "send it".
/// `known` is the WhatsApp window when the caller has it: while its message box
/// has focus, Windows can report the embedded browser as the front window.
pub fn stage_send(shared: &SharedRef, summary: String, known: Option<WindowTarget>) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let Some(target) = known
        .or_else(|| crate::win::target_for_hwnd(unsafe { GetForegroundWindow() } as isize))
        .filter(|target| target.exe.to_ascii_lowercase().starts_with("whatsapp") && target_is_foreground(target, false))
    else {
        return false;
    };
    shared.lock().map(|mut sh| {
        sh.live.pending_approval = Some(PendingApproval {
            summary,
            target,
            runtime_id: Vec::new(),
            action: PendingAction::Send,
            expires_at: crate::server::unix_now() + 45,
        });
    }).is_ok()
}

fn press_enter(target: &WindowTarget) -> Result<(), String> {
    send_unicode_text("\n", target)
}

fn start_menu_dirs() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(profile) = std::env::var_os("APPDATA") {
        roots.push(PathBuf::from(profile).join("Microsoft\\Windows\\Start Menu\\Programs"));
    }
    if let Some(program_data) = std::env::var_os("ProgramData") {
        roots.push(PathBuf::from(program_data).join("Microsoft\\Windows\\Start Menu\\Programs"));
    }
    roots
}

fn find_shortcut(app: &str) -> Result<Option<PathBuf>, String> {
    let needle = app.trim().to_lowercase();
    let mut dirs: VecDeque<(PathBuf, u8)> = start_menu_dirs().into_iter().map(|p| (p, 0)).collect();
    let mut visited = 0usize;
    let mut exact = None;
    while let Some((dir, depth)) = dirs.pop_front() {
        if depth > 6 {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > 4000 {
                return Err("The Start Menu shortcut search reached its limit.".into());
            }
            let path = entry.path();
            if path.is_dir() {
                dirs.push_back((path, depth + 1));
                continue;
            }
            if path
                .extension()
                .and_then(|x| x.to_str())
                .is_none_or(|x| !x.eq_ignore_ascii_case("lnk"))
            {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let name = stem.to_lowercase();
            if name == needle && exact.replace(path).is_some() {
                // Let the Windows catalog disambiguate duplicate shortcut files.
                return Ok(None);
            }
        }
    }
    Ok(exact)
}

struct StartApp {
    name: String,
    id: String,
}

/// The last app names read, for callers that must not wait for PowerShell.
static APP_NAMES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Never blocks on the catalog; an empty cache is filled in the background.
pub fn cached_app_names() -> Vec<String> {
    let names = APP_NAMES.lock().map(|names| names.clone()).unwrap_or_default();
    if names.is_empty() {
        std::thread::spawn(installed_app_names);
    }
    names
}

type Catalog = std::sync::MutexGuard<'static, Option<(Instant, Vec<StartApp>)>>;

/// The Start Menu apps, cached for a minute.
fn start_apps() -> Result<Catalog, String> {
    use std::os::windows::process::CommandExt;
    use std::sync::Mutex;
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    static CATALOG: Mutex<Option<(Instant, Vec<StartApp>)>> = Mutex::new(None);
    let mut guard = CATALOG.lock().map_err(|_| "The Start Menu catalog is unavailable.")?;
    if guard.as_ref().is_none_or(|(at, _)| at.elapsed() > Duration::from_secs(60)) {
        // The script is fixed. App names and voice input never enter a command line.
        let powershell = std::env::var_os("SystemRoot").map(PathBuf::from)
            .ok_or("I couldn't find the Windows installation folder.")?
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let script = r#"[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false); Get-StartApps | ForEach-Object { $_.Name + [char]9 + $_.AppID }"#;
        let mut command = Command::new(powershell);
        command.creation_flags(CREATE_NO_WINDOW).args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", script])
            .stdout(Stdio::piped()).stderr(Stdio::null());
        let apps: Vec<_> = collect_rg(command, 2048, Instant::now() + Duration::from_secs(4))
            .into_iter().filter_map(|line| {
                let (name, id) = line.split_once('\t')?;
                (!name.is_empty() && valid_app_id(id)).then(|| StartApp {
                    name: name.to_owned(),
                    id: id.to_owned(),
                })
            }).collect();
        if let Ok(mut names) = APP_NAMES.lock() {
            if !apps.is_empty() {
                *names = apps.iter().map(|app| app.name.clone()).collect();
            }
        }
        // A failure is cached too, so it is not retried on every request.
        *guard = Some((Instant::now(), apps));
    }
    if guard.as_ref().is_some_and(|(_, apps)| apps.is_empty()) {
        return Err("I couldn't read the Windows Start Menu catalog.".into());
    }
    Ok(guard)
}

pub fn installed_app_names() -> Vec<String> {
    start_apps()
        .map(|catalog| catalog.iter().flat_map(|(_, apps)| apps).map(|app| app.name.clone()).collect())
        .unwrap_or_default()
}

fn registered_app(name: &str) -> Result<StartApp, String> {
    let guard = start_apps()?;
    let apps = &guard.as_ref().unwrap().1;
    let needle = name.to_lowercase();
    let mut matches = apps.iter().filter(|app| app.name.to_lowercase() == needle);
    let app = matches.next().ok_or_else(|| format!("I couldn't find an installed app named '{name}'. Try its full Start Menu name."))?;
    if matches.any(|other| !other.id.eq_ignore_ascii_case(&app.id)) {
        return Err(format!("Windows lists more than one app named '{name}'. Open the intended app from Start."));
    }
    Ok(StartApp { name: app.name.clone(), id: app.id.clone() })
}

fn valid_app_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 180
        && id.bytes().all(|ch| ch.is_ascii_alphanumeric() || b".-_!{}+".contains(&ch))
}

fn launch_registered_app(app: &StartApp) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_LOCAL_SERVER};
    use windows::Win32::UI::Shell::{ApplicationActivationManager, IApplicationActivationManager, AO_NOERRORUI};

    let pid = if app.id.contains('!') {
        let _com = ComApartment::enter()
            .map_err(|_| "I couldn't connect to Windows app activation.")?;
        let activation: IApplicationActivationManager =
            unsafe { CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER) }
                .map_err(|_| "Windows app activation is unavailable.")?;
        let id = wide(&app.id);
        Some(unsafe { activation.ActivateApplication(PCWSTR(id.as_ptr()), PCWSTR::null(), AO_NOERRORUI) }
            .map_err(|_| format!("Windows couldn't launch {}.", app.name))?)
    } else {
        shell_open(&format!("shell:AppsFolder\\{}", app.id), None, &app.name)?.0
    };
    focus_installed_app(pid, &app.name, Some(&app.id))
}

fn window_app_id(target: &WindowTarget) -> Option<String> {
    use windows::core::{BSTR, GUID};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::PropertiesSystem::{
        IPropertyStore, SHGetPropertyStoreForWindow, PROPERTYKEY,
    };

    const APP_MODEL_ID: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
        pid: 5,
    };
    let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(HWND(target.hwnd as _)) }.ok()?;
    let property = unsafe { store.GetValue(&APP_MODEL_ID) }.ok()?;
    let id = BSTR::try_from(&property).ok()?.to_string();
    (!id.is_empty()).then_some(id)
}

fn focus_installed_app(pid: Option<u32>, name: &str, app_id: Option<&str>) -> Result<(), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    let com = ComApartment::enter().ok();
    let deadline = Instant::now() + Duration::from_secs(5);
    let name_lower = name.to_lowercase();
    loop {
        let foreground = unsafe { GetForegroundWindow() } as isize;
        let mut windows = crate::win::visible_windows();
        windows.retain(|w| !matches!(w.exe.as_str(), "explorer.exe" | "nyxie.exe"));
        windows.sort_by_key(|target| target.hwnd != foreground);
        let title_matches = |target: &WindowTarget| {
            let title = target.title.to_lowercase();
            title == name_lower || title.rsplit_once(" - ").is_some_and(|(_, suffix)| suffix == name_lower)
        };
        let unique_title = windows.iter().filter(|target| title_matches(target)).count() == 1;
        let identified = windows.iter().filter(|target| {
            pid == Some(crate::win::window_pid(target.hwnd as _))
                || app_id.is_some_and(|id| {
                    (com.is_some() && window_app_id(target).is_some_and(|actual| actual.eq_ignore_ascii_case(id)))
                        || (id.eq_ignore_ascii_case("MSEdge") && target.exe.eq_ignore_ascii_case("msedge.exe"))
                })
                || ((unique_title || target.hwnd == foreground) && title_matches(target))
        });
        for target in identified {
            if target.hwnd == foreground && target_is_foreground(target, false) {
                return Ok(());
            }
            if activate(target).is_ok() && target_is_foreground(target, false) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                break;
            }
        }
        if Instant::now() >= deadline {
            return Err(format!("Windows accepted the launch for {name}, but I couldn't verify its window came to the front."));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub fn open_app(app: &str) -> Result<String, String> {
    let app = app.trim();
    if app.is_empty() || app.chars().count() > 100 || app.chars().any(|c| c == '\r' || c == '\n') {
        return Err("Tell me the app name to open.".into());
    }
    let normalized = app
        .trim_end_matches(|c: char| !c.is_ascii_alphanumeric())
        .trim()
        .to_ascii_lowercase();
    if matches!(
        normalized.as_str(),
        "file explorer" | "explorer" | "windows explorer"
    ) {
        return open_explorer();
    }
    if matches!(normalized.as_str(), "notepad" | "note pad") {
        let (pid, previous) = shell_open("notepad.exe", None, "Notepad")?;
        focus_shell_target(pid, &["notepad.exe"], Some("Notepad"), previous, "Notepad")?;
        return Ok("opened Notepad".into());
    }
    if matches!(normalized.as_str(), "whatsapp" | "whats app") {
        open_whatsapp_uri("whatsapp:")?;
        return Ok("opened WhatsApp".into());
    }
    if let Some((browser, query, said_profile)) = crate::browser::request(app) {
        // "Chrome Remote Desktop" is an app, not a profile.
        if query.is_empty() || said_profile || find_shortcut(app)?.is_none() {
            if let (Some(exe), Some(profiles)) = (browser.executable(), browser.profiles()) {
                if query.is_empty() {
                    if let Some(question) = crate::browser::ask(browser, &profiles, None) {
                        return Err(question);
                    }
                }
                match profiles.pick(browser.name, &query) {
                    Ok(profile) => return open_browser_window(browser, &exe, profile),
                    Err(error) if said_profile => return Err(error),
                    Err(error) => return open_installed(app).map_err(|_| error),
                }
            }
        }
    }
    open_installed(app)
}

fn open_installed(app: &str) -> Result<String, String> {
    if let Some(shortcut) = find_shortcut(app)? {
        let shown_name = shortcut.file_stem().unwrap_or_default().to_string_lossy();
        let (pid, _) = shell_open(&shortcut.to_string_lossy(), None, app)?;
        let registered = registered_app(&shown_name).ok();
        focus_installed_app(pid, &shown_name, registered.as_ref().map(|app| app.id.as_str()))?;
        return Ok(format!("opened {}", shown_name));
    }
    let registered = registered_app(app)?;
    launch_registered_app(&registered)?;
    Ok(format!("opened {}", registered.name))
}

fn profile_argument(profile: Option<&str>) -> String {
    profile.map(|dir| format!("--profile-directory=\"{dir}\"")).unwrap_or_default()
}

fn open_browser_window(browser: &crate::browser::Browser, exe: &std::path::Path, profile: Option<&str>) -> Result<String, String> {
    let before: Vec<_> = crate::win::windows_for_exe(browser.exe).iter().map(|window| window.hwnd).collect();
    let (pid, previous) = shell_open(&exe.to_string_lossy(), Some(&profile_argument(profile)), browser.name)?;
    // Another profile's window may already be open: wait for the new one first.
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let new = crate::win::windows_for_exe(browser.exe).into_iter().find(|window| !before.contains(&window.hwnd));
        if new.is_some_and(|window| activate(&window).is_ok()) {
            return Ok(format!("opened {}", browser.name));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    focus_shell_target(pid, &[browser.exe], None, previous, browser.name)?;
    Ok(format!("opened {}", browser.name))
}

fn launch_url(exe: &std::path::Path, profile: &str, url: &str) -> Result<(Option<u32>, isize), String> {
    let parameters = format!("{} \"{url}\"", profile_argument(Some(profile)));
    shell_open(&exe.to_string_lossy(), Some(&parameters), "the browser")
}

/// Finish an opening after the user named a profile. `url` was checked before it was held.
pub fn open_profile(browser: &crate::browser::Browser, profile: &str, url: Option<&str>) -> Result<String, String> {
    let exe = browser.executable().ok_or_else(|| format!("I couldn't find {}.", browser.name))?;
    let Some(url) = url else {
        return open_browser_window(browser, &exe, Some(profile));
    };
    let (pid, previous) = launch_url(&exe, profile, url)?;
    focus_shell_target(pid, &[browser.exe], None, previous, "the browser")?;
    Ok(format!("opened {url}"))
}

/// Open a URL through Chrome or Brave with a profile when one is the default browser.
fn shell_open_url(url: &str) -> Result<(Option<u32>, isize), String> {
    // Anything that could split into a second argument takes the plain route.
    let safe = !url.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '\\'));
    let browser = default_browser().and_then(|id| crate::browser::BROWSERS.iter().find(|b| id.starts_with(b.prog_id)));
    if let Some((browser, exe, profiles)) = browser
        .filter(|_| safe)
        .and_then(|b| Some((b, b.executable()?, b.profiles()?)))
    {
        if let Some(question) = crate::browser::ask(browser, &profiles, Some(url)) {
            return Err(question);
        }
        if let Ok(Some(profile)) = profiles.pick(browser.name, "") {
            return launch_url(&exe, profile, url);
        }
    }
    shell_open(url, None, "the browser")
}

fn default_browser() -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};

    let key = wide(r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice");
    let value = wide("ProgId");
    let mut buffer = [0_u16; 128];
    let mut bytes = std::mem::size_of_val(&buffer) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ,
            std::ptr::null_mut(), buffer.as_mut_ptr().cast(), &mut bytes,
        )
    };
    (status == 0).then(|| String::from_utf16_lossy(&buffer).trim_end_matches('\0').to_string())
}

fn open_explorer() -> Result<String, String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    fn foreground_folder(windows: &[WindowTarget]) -> bool {
        let hwnd = unsafe { GetForegroundWindow() } as isize;
        windows.iter().any(|target| target.hwnd == hwnd)
    }

    let existing = folder_windows();
    if foreground_folder(&existing) || existing.first().is_some_and(|target| activate(target).is_ok()) {
        return Ok("opened File Explorer".into());
    }
    if !existing.is_empty() {
        return Ok("File Explorer is open in the background. Windows kept focus in the current app".into());
    }
    shell_open("explorer.exe", Some("shell:MyComputerFolder"), "File Explorer")?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let windows = folder_windows();
        if foreground_folder(&windows) {
            return Ok("opened File Explorer".into());
        }
        for target in windows.iter().take(3) {
            if activate(target).is_ok() {
                return Ok("opened File Explorer".into());
            }
        }
        if !windows.is_empty() {
            return Ok("opened File Explorer in the background. Windows kept focus in the current app".into());
        }
        if Instant::now() >= deadline {
            return Err("Windows accepted the File Explorer launch, but no folder window came to the foreground.".into());
        }
        std::thread::sleep(Duration::from_millis(70));
    }
}

fn open_whatsapp_uri(uri: &str) -> Result<(), String> {
    let (pid, previous) = shell_open(uri, None, "WhatsApp")?;
    focus_shell_target(pid, &["WhatsApp.Root.exe", "WhatsApp.exe"], None, previous, "WhatsApp")
}

pub fn whatsapp_number(value: &str) -> Option<String> {
    if !value.starts_with('+')
        || !value[1..].bytes().all(|ch| ch.is_ascii_digit() || b" -()".contains(&ch))
    {
        return None;
    }
    let digits = value.bytes().filter(u8::is_ascii_digit).map(char::from).collect::<String>();
    ((8..=15).contains(&digits.len()) && !digits.starts_with('0')).then_some(digits)
}

pub fn open_whatsapp_draft(number: &str, message: &str) -> Result<(), String> {
    let number = whatsapp_number(number)
        .ok_or("The contact needs an international phone number with a leading +.")?;
    if message.is_empty() || message.chars().count() > 500 || message.chars().any(char::is_control) {
        return Err("Give me a single-line WhatsApp message of up to 500 characters.".into());
    }
    open_whatsapp_uri(&format!("whatsapp://send?phone={number}&text={}", percent_encode(message)))
}

pub fn open_notification_app(source_id: &str, display_name: &str) -> Result<String, String> {
    if source_id.eq_ignore_ascii_case("Nyxie") && display_name.eq_ignore_ascii_case("Nyxie") {
        // Nyxie's registered app starts the existing overlay. Open its planner
        // explicitly so selecting the source has a window to foreground.
        crate::overlay::open_app()?;
        return Ok("opened Nyxie".into());
    }
    if source_id.split_once('!').is_some_and(|(family, app)| {
        !family.is_empty() && !app.is_empty() && source_id.len() <= 160
            && source_id.bytes().all(|ch| ch.is_ascii_alphanumeric() || b".-_!".contains(&ch))
    }) {
        let destination = format!("shell:AppsFolder\\{source_id}");
        let (pid, previous) = shell_open(&destination, None, "the notification app")?;
        focus_shell_target(pid, &[], Some(display_name), previous, "the notification app")?;
        return Ok(format!("opened {display_name}"));
    }
    open_app(display_name)
}

/// Create a new local note and open that exact document in Notepad. No
/// keyboard events are sent, so switching focus cannot redirect the text.
pub fn open_notepad_and_type(text: &str) -> Result<String, String> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT_NOTE: AtomicU32 = AtomicU32::new(0);
    let text = text.trim();
    if text.is_empty() || text.chars().count() > 900 || text.contains('\0') {
        return Err("Give me non-empty text under 900 characters for the note.".into());
    }
    let dir = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir).join("nyxie").join("notes");
    std::fs::create_dir_all(&dir).map_err(|_| "I couldn't create Nyxie's local notes folder.")?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| "The system clock is unavailable.")?.as_millis();
    let serial = NEXT_NOTE.fetch_add(1, Ordering::Relaxed);
    let name = format!("Nyxie note {stamp}-{}-{serial}", std::process::id());
    let path = dir.join(format!("{name}.txt"));
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)
        .map_err(|_| "I couldn't create a new note.")?;
    if file.write_all(text.as_bytes()).and_then(|_| file.sync_all()).is_err() {
        drop(file);
        let _ = std::fs::remove_file(&path);
        return Err("I couldn't save the new note.".into());
    }
    drop(file);

    let argument = format!("\"{}\"", path.display());
    let saved = || format!("I saved the note at {}. Windows didn't bring that document to the front.", path.display());
    shell_open("notepad.exe", Some(&argument), "the new Notepad note").map_err(|_| saved())?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(target) = crate::win::windows_for_exe("notepad.exe").into_iter()
            .find(|target| target.title.starts_with(&name))
        {
            if activate(&target).is_ok() && target_is_foreground(&target, true) {
                return Ok("saved your text and opened it in a new Notepad document".into());
            }
        }
        std::thread::sleep(Duration::from_millis(65));
    }
    Err(saved())
}

pub(crate) struct ComApartment(bool);

impl ComApartment {
    fn enter() -> windows::core::Result<Self> {
        use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
        let status = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if status == RPC_E_CHANGED_MODE {
            // CPAL already initialized COM in the voice thread as STA.
            // Use that apartment without taking ownership of its lifetime.
            return Ok(Self(false));
        }
        status.ok().map(|_| Self(true))
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

#[cfg(test)]
#[test]
fn app_automation_can_use_the_voice_threads_existing_com_apartment() {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok().unwrap();
    let borrowed = ComApartment::enter().unwrap();
    assert!(!borrowed.0);
    drop(borrowed);
    let existing = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    assert_eq!(existing.0, 1, "the original STA must remain initialized");
    unsafe {
        CoUninitialize();
        CoUninitialize();
    }
}

pub(crate) fn window_automation(
    target: &WindowTarget,
) -> Result<(ComApartment, windows::Win32::UI::Accessibility::IUIAutomation, windows::Win32::UI::Accessibility::IUIAutomationElement), String> {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Accessibility::{IUIAutomation, CUIAutomation};

    let apartment = ComApartment::enter().map_err(|_| "Windows UI Automation couldn't initialize.")?;
    let automation: IUIAutomation = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
        .map_err(|_| "Windows UI Automation couldn't connect to the app.")?;
    let root = unsafe { automation.ElementFromHandle(HWND(target.hwnd as *mut std::ffi::c_void)) }
        .map_err(|_| "I couldn't find the app's accessible controls.")?;
    Ok((apartment, automation, root))
}

/// Every control of a window. Apps like WhatsApp keep their content in a child
/// window that the top window's own tree does not include.
pub(crate) fn window_elements(
    target: &WindowTarget,
) -> Result<(ComApartment, Vec<windows::Win32::UI::Accessibility::IUIAutomationElement>), String> {
    window_elements_of(target, &[])
}

/// With `kinds`, only on-screen controls of those types. A browser lists its page
/// before its tab strip, so unfiltered a long page uses up the limit below.
pub(crate) fn window_elements_of(
    target: &WindowTarget,
    kinds: &[windows::Win32::UI::Accessibility::UIA_CONTROLTYPE_ID],
) -> Result<(ComApartment, Vec<windows::Win32::UI::Accessibility::IUIAutomationElement>), String> {
    use windows::Win32::Foundation::HWND;
    use windows::core::VARIANT;
    use windows::Win32::UI::Accessibility::{
        TreeScope_Descendants, UIA_ControlTypePropertyId, UIA_DocumentControlTypeId, UIA_IsOffscreenPropertyId,
        UIA_ProcessIdPropertyId,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::EnumChildWindows;

    unsafe extern "system" fn collect(hwnd: windows_sys::Win32::Foundation::HWND, list: isize) -> i32 {
        let list = &mut *(list as *mut Vec<isize>);
        list.push(hwnd as isize);
        i32::from(list.len() < 64)
    }

    let (com, automation, root) = window_automation(target)?;
    // The tree can reach into other apps (and their controls use up the limit
    // below), so match only processes that own this window or one inside it.
    // Store apps keep their content in a child window of a second process.
    let mut children: Vec<isize> = Vec::new();
    unsafe { EnumChildWindows(target.hwnd as _, Some(collect), &mut children as *mut _ as isize) };
    let mut pids: Vec<u32> = std::iter::once(target.hwnd)
        .chain(children.iter().copied())
        .map(|hwnd| crate::win::window_pid(hwnd as windows_sys::Win32::Foundation::HWND))
        .filter(|pid| *pid != 0)
        .collect();
    pids.sort_unstable();
    pids.dedup();
    let webviews = crate::win::webviews_of(&pids);
    pids.extend(webviews.iter().copied());
    let mut ours: Option<windows::Win32::UI::Accessibility::IUIAutomationCondition> = None;
    for pid in pids {
        let one = unsafe { automation.CreatePropertyCondition(UIA_ProcessIdPropertyId, &VARIANT::from(pid as i32)) };
        ours = Some(
            match ours {
                Some(rest) => one.and_then(|one| unsafe { automation.CreateOrCondition(&rest, &one) }),
                None => one,
            }
            .map_err(|_| "I couldn't read that app's controls.")?,
        );
    }
    let mut ours = ours.ok_or("I couldn't read that app's controls.")?;
    let mut wanted_kind: Option<windows::Win32::UI::Accessibility::IUIAutomationCondition> = None;
    for kind in kinds {
        let one = unsafe { automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(kind.0)) };
        wanted_kind = Some(
            match wanted_kind {
                Some(rest) => one.and_then(|one| unsafe { automation.CreateOrCondition(&rest, &one) }),
                None => one,
            }
            .map_err(|_| "I couldn't read that app's controls.")?,
        );
    }
    if let Some(kind) = wanted_kind {
        ours = unsafe {
            automation
                .CreatePropertyCondition(UIA_IsOffscreenPropertyId, &VARIANT::from(false))
                .and_then(|shown| automation.CreateAndCondition(&shown, &kind))
                .and_then(|kind| automation.CreateAndCondition(&ours, &kind))
        }
        .map_err(|_| "I couldn't read that app's controls.")?;
    }
    let below = |element: &windows::Win32::UI::Accessibility::IUIAutomationElement,
                 condition: &windows::Win32::UI::Accessibility::IUIAutomationCondition| {
        let Ok(all) = (unsafe { element.FindAll(TreeScope_Descendants, condition) }) else {
            return Vec::new();
        };
        (0..unsafe { all.Length() }.unwrap_or(0).min(3000))
            .filter_map(|index| unsafe { all.GetElement(index) }.ok())
            .collect::<Vec<_>>()
    };
    // An embedded-browser app: read its page directly. Walking the whole window
    // also walks other apps and takes seconds.
    if !webviews.is_empty() {
        let document = unsafe {
            automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_DocumentControlTypeId.0))
        }
        .map_err(|_| "I couldn't read that app's controls.")?;
        let page = children
            .iter()
            .filter_map(|child| unsafe { automation.ElementFromHandle(HWND(*child as *mut std::ffi::c_void)) }.ok())
            .filter_map(|element| unsafe { element.FindFirst(TreeScope_Descendants, &document) }.ok())
            .find(|page| unsafe { page.CurrentProcessId() }.is_ok_and(|pid| webviews.contains(&(pid as u32))));
        if let Some(page) = page {
            return Ok((com, below(&page, &ours)));
        }
    }
    let mut found = below(&root, &ours);
    // Some apps show their content only through child windows, which also
    // repeat each other's controls.
    let mut seen = std::collections::HashSet::new();
    found.retain(|e| runtime_id(e).is_none_or(|id| seen.insert(id)));
    for child in children {
        if let Ok(element) = unsafe { automation.ElementFromHandle(HWND(child as *mut std::ffi::c_void)) } {
            found.extend(below(&element, &ours).into_iter().filter(|e| runtime_id(e).is_none_or(|id| seen.insert(id))));
        }
    }
    Ok((com, found))
}

fn set_text_in_focused_blank_editor(
    target: &WindowTarget,
    text: &str,
) -> Result<(), String> {
    use windows::core::BSTR;
    use windows::Win32::UI::Accessibility::{
        IUIAutomationValuePattern, TreeScope_Descendants,
        UIA_DocumentControlTypeId, UIA_EditControlTypeId, UIA_ValuePatternId,
    };

    let (_apartment, automation, root) = window_automation(target)?;
    let all = unsafe {
        automation
            .CreateTrueCondition()
            .and_then(|condition| root.FindAll(TreeScope_Descendants, &condition))
    }
    .map_err(|_| "I couldn't inspect the editor in the requested app.".to_string())?;
    let count = unsafe { all.Length() }.unwrap_or(0);
    let mut editor = None;
    for index in 0..count {
        let Ok(element) = (unsafe { all.GetElement(index) }) else {
            continue;
        };
        let Ok(control_type) = (unsafe { element.CurrentControlType() }) else {
            continue;
        };
        if control_type != UIA_EditControlTypeId && control_type != UIA_DocumentControlTypeId {
            continue;
        }
        if !unsafe { element.CurrentHasKeyboardFocus() }.is_ok_and(|focused| focused.0 != 0) {
            continue;
        }
        let Ok(pattern) = (unsafe {
            element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
        }) else {
            continue;
        };
        let Ok(current) = (unsafe { pattern.CurrentValue() }) else {
            continue;
        };
        if !current.as_wide().is_empty() {
            return Err("The active editor already contains text. Open a blank editor first.".into());
        }
        if !unsafe { pattern.CurrentIsReadOnly() }.is_ok_and(|read_only| read_only.0 == 0) {
            continue;
        }
        editor = Some(pattern);
        break;
    }
    let editor = editor.ok_or_else(|| {
        "I couldn't verify a focused, blank editor in the requested app.".to_string()
    })?;
    if !target_is_foreground(target, false) {
        return Err("The requested app moved out of the foreground.".into());
    }
    unsafe { editor.SetValue(&BSTR::from(text)) }
        .map_err(|_| "The editor rejected the text.".to_string())?;
    let written = unsafe { editor.CurrentValue() }
        .map_err(|_| "I couldn't read the editor back to confirm the text.".to_string())?;
    if written.as_wide() != text.encode_utf16().collect::<Vec<_>>().as_slice() {
        return Err("The editor doesn't match your request. Check the text before retrying.".into());
    }
    Ok(())
}

/// Type into the last application Mukul was using. This never presses Enter or
/// submits a form; actions that send a message use their separate guarded path.
pub fn type_into_foreground(shared: &SharedRef, text: &str) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > 900 || text.chars().any(char::is_control) {
        return Err("Give me one line of text under 900 characters to type.".into());
    }
    let target = shared
        .lock()
        .map_err(|_| "Nyxie's state is busy")?
        .live
        .last_foreground
        .clone()
        .ok_or("I don't have an active app window to type into yet.")?;
    activate(&target)?;
    if !target_is_foreground(&target, true) {
        return Err("The requested window changed before I could type.".into());
    }
    send_unicode_text(text, &target)?;
    if !target_is_foreground(&target, true) {
        return Err(
            "The target app lost focus while I typed. Please check before retrying.".into(),
        );
    }
    Ok(format!(
        "typed the text in {} without sending it",
        target.title
    ))
}

/// Permit a bare follow-up such as "type hello" only while the saved target is
/// Notepad and Notepad (or Nyxie's non-activating overlay) still owns focus.
/// This keeps the split voice workflow useful without treating Codex/Claude as
/// implicit typing targets.
pub fn last_foreground_is_notepad(shared: &SharedRef) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    let Some(target) = shared
        .lock()
        .ok()
        .and_then(|state| state.live.last_foreground.clone())
    else {
        return false;
    };
    if !target.exe.eq_ignore_ascii_case("notepad.exe") {
        return false;
    }
    let foreground = unsafe { GetForegroundWindow() };
    if foreground.is_null() {
        return false;
    }
    if foreground as isize == target.hwnd {
        return true;
    }
    crate::win::exe_for_pid(crate::win::window_pid(foreground))
        .is_some_and(|exe| exe.eq_ignore_ascii_case("nyxie.exe"))
}

pub(crate) fn target_is_foreground(target: &WindowTarget, require_original_title: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let foreground = unsafe { GetForegroundWindow() };
    // An app's embedded browser can hold the focus in a window of its own; it
    // counts only when the target app's process started it.
    let pid = crate::win::window_pid(foreground);
    if foreground as isize != target.hwnd
        && !require_original_title
        && crate::win::exe_for_pid(pid).is_some_and(|exe| exe.eq_ignore_ascii_case("msedgewebview2.exe"))
    {
        let owner = crate::win::window_pid(target.hwnd as windows_sys::Win32::Foundation::HWND);
        return crate::win::started_by(pid, owner);
    }
    foreground as isize == target.hwnd
        && crate::win::exe_for_pid(crate::win::window_pid(foreground))
            .is_some_and(|exe| exe.eq_ignore_ascii_case(&target.exe))
        && (!require_original_title || crate::win::window_title(foreground) == target.title)
}

pub(crate) fn send_unicode_text(text: &str, target: &WindowTarget) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
    };
    let mut inputs = Vec::with_capacity(16);
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        let key = match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                Some(0x0D)
            }
            '\n' => Some(0x0D),
            '\t' => Some(0x09),
            _ => None,
        };
        if let Some(vk) = key {
            for flags in [0, KEYEVENTF_KEYUP] {
                inputs.push(INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: vk,
                            wScan: 0,
                            dwFlags: flags,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                });
            }
        } else {
            let mut encoded = [0u16; 2];
            for unit in ch.encode_utf16(&mut encoded).iter().copied() {
                for flags in [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP] {
                    inputs.push(INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: 0,
                                wScan: unit,
                                dwFlags: flags,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    });
                }
            }
        }
        // Send small chunks so slower Windows text controls can process input
        // between words. A single long SendInput burst can report every event
        // accepted while a control displays only the first word.
        if inputs.len() >= 16 || ch.is_whitespace() {
            send_unicode_batch(&inputs)?;
            inputs.clear();
            std::thread::sleep(Duration::from_millis(if ch.is_whitespace() {
                18
            } else {
                7
            }));
            if !target_is_foreground(target, false) {
                return Err(
                    "The target app lost focus while typing; I stopped before sending more text."
                        .into(),
                );
            }
        }
    }
    if !inputs.is_empty() {
        send_unicode_batch(&inputs)?;
    }
    std::thread::sleep(Duration::from_millis(24));
    if !target_is_foreground(target, false) {
        return Err(
            "The target app lost focus while typing; please check the partial text.".into(),
        );
    }
    Ok(())
}

fn send_unicode_batch(
    inputs: &[windows_sys::Win32::UI::Input::KeyboardAndMouse::INPUT],
) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT};
    if inputs.is_empty() {
        return Ok(());
    }
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    if sent != inputs.len() as u32 {
        return Err(format!(
            "Windows accepted only part of this text batch ({sent}/{} events).",
            inputs.len()
        ));
    }
    Ok(())
}

pub(crate) fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn open_browser_tab(value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > 500 {
        return Err("Tell me a URL or search phrase.".into());
    }
    let url = if value.starts_with("https://") || value.starts_with("http://") {
        value.to_string()
    } else if !value.contains(char::is_whitespace) && value.contains('.') {
        format!("https://{value}")
    } else {
        format!("https://www.google.com/search?q={}", percent_encode(value))
    };
    if !(url.starts_with("https://") || url.starts_with("http://")) || url.contains(['\r', '\n']) {
        return Err("That doesn't look like a web address.".into());
    }
    let (pid, previous) = shell_open_url(&url)?;
    focus_shell_target(
        pid,
        &[
            "msedge.exe",
            "chrome.exe",
            "firefox.exe",
            "brave.exe",
            "opera.exe",
        ],
        None,
        previous,
        "the browser",
    )?;
    Ok(format!("opened {url}"))
}

pub(crate) fn activate(target: &WindowTarget) -> Result<(), String> {
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsWindow,
        SetForegroundWindow, ShowWindow, SW_RESTORE,
    };
    let hwnd = target.hwnd as windows_sys::Win32::Foundation::HWND;
    let still_target = || {
        let pid = crate::win::window_pid(hwnd);
        crate::win::exe_for_pid(pid).is_some_and(|exe| exe.eq_ignore_ascii_case(&target.exe))
    };
    let deadline = Instant::now() + Duration::from_millis(900);
    loop {
        unsafe {
            if IsWindow(hwnd) == 0 {
                return Err("The app window is no longer open.".into());
            }
            if !still_target() {
                return Err("That window has changed since Nyxie last saw it.".into());
            }
            let current_thread = GetCurrentThreadId();
            let foreground_thread =
                GetWindowThreadProcessId(GetForegroundWindow(), std::ptr::null_mut());
            let target_thread = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());
            let joined_foreground = foreground_thread != 0
                && foreground_thread != current_thread
                && AttachThreadInput(current_thread, foreground_thread, 1) != 0;
            let joined_target = target_thread != 0
                && target_thread != current_thread
                && AttachThreadInput(current_thread, target_thread, 1) != 0;
            ShowWindow(hwnd, SW_RESTORE);
            BringWindowToTop(hwnd);
            SetForegroundWindow(hwnd);
            if joined_target {
                AttachThreadInput(current_thread, target_thread, 0);
            }
            if joined_foreground {
                AttachThreadInput(current_thread, foreground_thread, 0);
            }
            if GetForegroundWindow() == hwnd && still_target() {
                return Ok(());
            }
        }
        if Instant::now() >= deadline {
            return Err("Windows did not focus the requested app.".into());
        }
        // Shell-activated apps can take several hundred milliseconds to finish
        // foreground transitions. Retry while the same verified app window is
        // alive; the caller still sends no input until this function succeeds.
        std::thread::sleep(Duration::from_millis(45));
    }
}

/// A real left click on a control that offers no accessibility action. Refuses
/// if another window covers it, and puts the pointer back.
pub(crate) fn click_element(
    element: &windows::Win32::UI::Accessibility::IUIAutomationElement,
    target: &WindowTarget,
) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{mouse_event, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, GetCursorPos, SetCursorPos, WindowFromPoint, GA_ROOT};
    let mut before = unsafe { std::mem::zeroed() };
    if unsafe { GetCursorPos(&mut before) } == 0 {
        return Err("I couldn't use the pointer.".into());
    }
    // A window that just opened can still be moving into place, so look again.
    let mut clicked = false;
    for _ in 0..12 {
        let Some(rect) = unsafe { element.CurrentBoundingRectangle() }.ok().filter(|r| r.right > r.left && r.bottom > r.top) else {
            std::thread::sleep(Duration::from_millis(150));
            continue;
        };
        let point = windows_sys::Win32::Foundation::POINT { x: (rect.left + rect.right) / 2, y: (rect.top + rect.bottom) / 2 };
        unsafe {
            SetCursorPos(point.x, point.y);
            clicked = target_is_foreground(target, false)
                && GetAncestor(WindowFromPoint(point), GA_ROOT) == target.hwnd as windows_sys::Win32::Foundation::HWND;
            if clicked {
                mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
                mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
            }
        }
        std::thread::sleep(Duration::from_millis(if clicked { 60 } else { 150 }));
        if clicked {
            break;
        }
    }
    unsafe { SetCursorPos(before.x, before.y) };
    if clicked {
        Ok(())
    } else {
        Err("Another window covers that, so I didn't click.".into())
    }
}

pub fn scroll(shared: &SharedRef, direction: &str, notches: u32) -> Result<String, String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{mouse_event, MOUSEEVENTF_WHEEL};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetAncestor, GetCursorPos, GetWindowRect, SetCursorPos, WindowFromPoint, GA_ROOT,
    };
    let target = shared
        .lock()
        .map_err(|_| "Nyxie's state is busy")?
        .live
        .last_foreground
        .clone()
        .ok_or("I don't have an app window to scroll yet.")?;
    activate(&target)?;
    let sign = match direction {
        "up" => 1i32,
        "down" => -1i32,
        _ => return Err("Scroll direction must be up or down.".into()),
    };
    let amount = notches.clamp(1, 12) as i32 * 120 * sign;
    unsafe {
        let hwnd = target.hwnd as windows_sys::Win32::Foundation::HWND;
        let mut rect = std::mem::zeroed();
        let mut before = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut rect) == 0 || GetCursorPos(&mut before) == 0 {
            return Err("I couldn't locate that window to scroll it.".into());
        }
        let centre = windows_sys::Win32::Foundation::POINT {
            x: (rect.left + rect.right) / 2,
            y: (rect.top + rect.bottom) / 2,
        };
        SetCursorPos(centre.x, centre.y);
        // A window that just opened can still be animating into place.
        let over_target = (0..10).any(|_| {
            let hit = GetAncestor(WindowFromPoint(centre), GA_ROOT) == hwnd;
            if !hit {
                std::thread::sleep(Duration::from_millis(60));
            }
            hit
        });
        if over_target {
            mouse_event(MOUSEEVENTF_WHEEL, 0, 0, amount, 0);
            std::thread::sleep(Duration::from_millis(40));
        }
        SetCursorPos(before.x, before.y);
        if !over_target {
            return Err("Another window covers that one, so I didn't scroll.".into());
        }
    }
    Ok(format!("scrolled {direction} in {}", target.title))
}

pub fn tell_claude(shared: &SharedRef, message: &str) -> Result<String, String> {
    let message = message.trim();
    if message.is_empty() || message.chars().count() > 1200 || message.chars().any(char::is_control) {
        return Err("Keep the Claude message to a single line under 1,200 characters.".into());
    }
    let target = shared
        .lock()
        .map_err(|_| "Nyxie's state is busy")?
        .live
        .last_foreground
        .clone()
        .ok_or("I can't see a previously focused Claude window.")?;
    if !target.exe.eq_ignore_ascii_case("Claude.exe") {
        return Err(format!(
            "The last active app was '{}', not Claude. Open Claude and ask me again.",
            target.title
        ));
    }
    activate(&target)?;
    set_text_in_focused_blank_editor(&target, message)?;
    Ok("placed your message in the focused Claude editor. Review it there and send it".into())
}

pub fn stage_approval(shared: &SharedRef, summary: &str) -> Result<String, String> {
    let target = shared.lock().map_err(|_| "Nyxie's state is busy")?.live
        .last_foreground
        .clone()
        .ok_or("I can't find an active Claude or Codex window to confirm.")?;
    if !matches!(target.exe.to_ascii_lowercase().as_str(), "claude.exe" | "codex.exe") {
        return Err(format!(
            "The last active app was '{}', not a Claude or Codex approval window.",
            target.title
        ));
    }
    activate(&target)?;
    if !target_is_foreground(&target, true) {
        return Err("The approval window changed. Find the current prompt and ask again.".into());
    }
    let (_com, automation, root) = window_automation(&target)?;
    let (button, id) = approval_button(&automation, &root, None)?;
    let summary = summary.trim();
    let summary = format!("{button}: {}", summary.chars().take(140).collect::<String>());
    let mut sh = shared.lock().map_err(|_| "Nyxie's state is busy")?;
    sh.live.pending_approval = Some(PendingApproval {
        summary,
        target: target.clone(),
        runtime_id: id,
        action: PendingAction::Approve,
        expires_at: crate::server::unix_now() + 45,
    });
    Ok(format!(
        "waiting for your confirmation for {button} in {}",
        target.title
    ))
}

fn approval_button(
    automation: &windows::Win32::UI::Accessibility::IUIAutomation,
    root: &windows::Win32::UI::Accessibility::IUIAutomationElement,
    invoke_id: Option<&[i32]>,
) -> Result<(String, Vec<i32>), String> {
    use windows::core::VARIANT;
    use windows::Win32::UI::Accessibility::{
        IUIAutomationInvokePattern, TreeScope_Descendants, UIA_ButtonControlTypeId,
        UIA_ControlTypePropertyId, UIA_InvokePatternId,
    };

    let controls = unsafe {
        automation.CreatePropertyCondition(
            UIA_ControlTypePropertyId, &VARIANT::from(UIA_ButtonControlTypeId.0),
        ).and_then(|condition| root.FindAll(TreeScope_Descendants, &condition))
    }.map_err(|_| "I couldn't inspect the approval controls.")?;
    let mut candidate = None;
    for index in 0..unsafe { controls.Length() }.unwrap_or(0).min(250) {
        let Ok(control) = (unsafe { controls.GetElement(index) }) else { continue; };
        let Ok(name) = (unsafe { control.CurrentName() }) else { continue; };
        let name = name.to_string();
        if !matches!(name.trim().to_ascii_lowercase().as_str(), "approve" | "allow once" | "yes, proceed")
            || !unsafe { control.CurrentIsEnabled() }.is_ok_and(|enabled| enabled.0 != 0)
            || !unsafe { control.CurrentIsOffscreen() }.is_ok_and(|offscreen| offscreen.0 == 0)
        {
            continue;
        }
        let Ok(action) = (unsafe { control.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) }) else { continue; };
        let Some(id) = runtime_id(&control) else { continue; };
        if invoke_id.is_some_and(|expected| expected != id) {
            continue;
        }
        if candidate.replace((name, id, action)).is_some() {
            return Err("I found more than one approval button. Choose the right one in the app.".into());
        }
    }
    let (name, id, action) = candidate.ok_or("I couldn't verify the approval button. Review the prompt in its app.")?;
    if invoke_id.is_some() {
        unsafe { action.Invoke() }.map_err(|_| "The approval control couldn't be activated.")?;
    }
    Ok((name, id))
}

pub(crate) fn runtime_id(control: &windows::Win32::UI::Accessibility::IUIAutomationElement) -> Option<Vec<i32>> {
    use windows::Win32::System::Ole::{
        SafeArrayDestroy, SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound,
    };
    let array = unsafe { control.GetRuntimeId() }.ok()?;
    if array.is_null() {
        return None;
    }
    let id = (|| {
        let start = unsafe { SafeArrayGetLBound(array, 1) }.ok()?;
        let end = unsafe { SafeArrayGetUBound(array, 1) }.ok()?;
        if end < start || end.checked_sub(start)? > 31 {
            return None;
        }
        (start..=end).map(|index| {
            let mut value = 0_i32;
            unsafe { SafeArrayGetElement(array, &index, (&mut value as *mut i32).cast()) }.ok()?;
            Some(value)
        }).collect::<Option<Vec<_>>>()
    })();
    let _ = unsafe { SafeArrayDestroy(array) };
    id
}

pub fn resolve_approval(shared: &SharedRef, confirm: bool) -> Result<String, String> {
    let pending = {
        let mut sh = shared.lock().map_err(|_| "Nyxie's state is busy")?;
        let pending = sh
            .live
            .pending_approval
            .take()
            .ok_or("There is no approval waiting.")?;
        sh.store.save();
        pending
    };
    if !confirm {
        return Ok("cancelled the pending approval".into());
    }
    if crate::server::unix_now() > pending.expires_at {
        return Err("The approval request expired. Ask about the current prompt again.".into());
    }
    activate(&pending.target)?;
    if !target_is_foreground(&pending.target, true) {
        return Err("The approval window changed. Review the current prompt in its app.".into());
    }
    match &pending.action {
        PendingAction::Send => {
            press_enter(&pending.target)?;
            return Ok("pressed Enter in WhatsApp to send your draft".into());
        }
        PendingAction::Click => return crate::control::click_confirmed(&pending.target, &pending.runtime_id),
        PendingAction::Key(name) => return crate::control::send_key(name, &pending.target),
        PendingAction::Approve => {}
    }
    let (_com, automation, root) = window_automation(&pending.target)?;
    let (button, _) = approval_button(&automation, &root, Some(&pending.runtime_id))?;
    Ok(format!(
        "activated {button} in {} after your confirmation",
        pending.target.title
    ))
}

#[cfg(test)]
#[test]
#[ignore = "needs this PC's Windows Search index"]
fn windows_search_index_answers() {
    let found = indexed_documents(&["the".into()], Instant::now() + Duration::from_secs(8));
    println!("index returned {} documents", found.len());
    assert!(!found.is_empty());
}
