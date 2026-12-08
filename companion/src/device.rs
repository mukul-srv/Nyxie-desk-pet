//! HTTP link to the pet (see src/pet/main.cpp for the API).

use std::time::{Duration, Instant};

use serde_json::{json, Value};

static CURRENT_BASE: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// Pet base URL as last discovered (used by the app's /pet proxy).
pub fn current_base() -> Option<String> {
    let b = CURRENT_BASE.lock().ok()?.clone();
    (!b.is_empty()).then_some(b)
}

/// Raw link to the robot's TCP port 81: [type u8][len u32 LE][bytes] -> 'K' / 'E'.
/// Big payloads (media frames 'J', album art 'A') go here: the robot's HTTP server crashed
/// reading large bodies (album art JSON took it down, and the retry put it in a boot loop).
struct RawLink {
    sock: Option<std::net::TcpStream>,
    host: String,
    retry_at: Option<Instant>, // backing off until then after a failure
}

static RAW: std::sync::Mutex<RawLink> = std::sync::Mutex::new(RawLink {
    sock: None,
    host: String::new(),
    retry_at: None,
});

/// Ok(true) = robot took it, Ok(false) = robot refused it, Err = link down (try again later).
pub fn send_raw(kind: u8, data: &[u8]) -> Result<bool, String> {
    use std::io::{Read, Write};
    let base = current_base().ok_or("robot not found")?;
    let host = base
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .split(':')
        .next()
        .unwrap_or("")
        .to_string();
    let mut l = RAW.lock().map_err(|_| "link busy")?;
    if l.host != host {
        l.sock = None;
        l.host = host.clone();
    }
    if l.sock.is_none() {
        if l.retry_at.is_some_and(|t| Instant::now() < t) {
            return Err("link backing off".into());
        }
        let addr = format!("{host}:81")
            .parse::<std::net::SocketAddr>()
            .map_err(|e| e.to_string())?;
        match std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(2)) {
            Ok(s) => {
                let _ = s.set_nodelay(true);
                let _ = s.set_read_timeout(Some(Duration::from_secs(4)));
                let _ = s.set_write_timeout(Some(Duration::from_secs(4)));
                l.sock = Some(s);
            }
            Err(e) => {
                l.retry_at = Some(Instant::now() + Duration::from_secs(10));
                return Err(format!("link connect: {e}"));
            }
        }
    }
    let mut msg = Vec::with_capacity(data.len() + 5);
    msg.push(kind);
    msg.extend_from_slice(&(data.len() as u32).to_le_bytes());
    msg.extend_from_slice(data);
    let mut ack = [0u8; 1];
    let sock = l.sock.as_mut().unwrap();
    match sock.write_all(&msg).and_then(|_| sock.read_exact(&mut ack)) {
        Ok(()) => Ok(ack[0] == b'K'),
        Err(e) => {
            l.sock = None;
            l.retry_at = Some(Instant::now() + Duration::from_secs(2));
            Err(format!("link: {e}"))
        }
    }
}

/// Windows switches the Mobile Hotspot off when nothing is connected for a
/// while; the robot can't come back without it. Turn it on again (at most
/// once a minute, in the background).
fn ensure_hotspot() {
    static LAST: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
    {
        let Ok(mut g) = LAST.lock() else { return };
        if g.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
            return;
        }
        *g = Some(Instant::now());
    }
    std::thread::spawn(|| {
        let mut cmd = std::process::Command::new("powershell");
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            include_str!("../../tools/hotspot.ps1"),
        ]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        if let Ok(out) = cmd.output() {
            let msg = String::from_utf8_lossy(&out.stdout);
            if !msg.contains("already on") {
                crate::log(&format!("hotspot: {}", msg.trim()));
            }
        }
    });
}

/// Fire-and-forget POST to the robot (3 s timeout, own thread). False = robot not known.
/// The only robot call path for commands / menus / gestures: never blocks a lock or the UI.
pub fn post_async(path: &str, body: serde_json::Value) -> bool {
    let Some(base) = current_base() else {
        return false;
    };
    let url = format!("{base}{path}");
    std::thread::spawn(move || {
        let _ = ureq::post(&url)
            .timeout(Duration::from_secs(3))
            .send_json(body);
    });
    true
}

fn publish_base(b: &str) {
    if let Ok(mut g) = CURRENT_BASE.lock() {
        *g = b.to_string();
    }
}

pub struct Device {
    base: String,
    agent: ureq::Agent,
    online: Option<bool>,
    last_scan: Option<Instant>,
}

impl Device {
    pub fn new(host: &str) -> Self {
        Self::with_timeout(host, Duration::from_millis(3000))
    }

    pub fn with_timeout(host: &str, timeout: Duration) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(timeout.min(Duration::from_millis(1500)))
            .timeout(timeout)
            .build();
        Self {
            // The overlay is a complete desktop pet on its own. Only use the
            // optional ESP32 link when Mukul explicitly configured a host.
            base: if host.trim().is_empty() {
                String::new()
            } else {
                format!("http://{host}")
            },
            agent,
            online: None,
            last_scan: None,
        }
    }

    pub fn is_online(&self) -> bool {
        self.online == Some(true)
    }

    pub fn post(&self, path: &str, body: &Value) -> Result<Value, String> {
        if self.base.is_empty() {
            return Err("optional desk display is not configured; start Nyxie with --host <IP> to enable it".into());
        }
        self.agent
            .post(&format!("{}{path}", self.base))
            .send_json(body.clone())
            .map_err(|e| e.to_string())?
            .into_json::<Value>()
            .map_err(|e| e.to_string())
    }

    /// Sends one state update; returns pet events (e.g. "pomo_break") on success.
    /// Logs only when reachability changes.
    pub fn send_state(&mut self, payload: &Value) -> Option<Vec<String>> {
        if self.base.is_empty() {
            return None;
        }
        let res = self.post("/api/state", payload);
        let ok = res.is_ok();
        match (&res, self.online) {
            (Err(e), Some(true) | None) => {
                crate::log(&format!("pet unreachable at {}: {e}", self.base))
            }
            (Ok(_), Some(false) | None) => {
                crate::log(&format!("pet connected at {}", self.base));
                publish_base(&self.base);
            }
            _ => {}
        }
        self.online = Some(ok);
        if !ok {
            self.rediscover();
        }
        let v = res.ok()?;
        Some(
            v["events"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|e| e.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
        )
    }

    /// Robot's DHCP IP on the hotspot can change. When unreachable, look at
    /// the ARP table for 192.168.137.x neighbours and probe each for the pet API.
    fn rediscover(&mut self) {
        if self
            .last_scan
            .is_some_and(|t| t.elapsed() < Duration::from_secs(15))
        {
            return;
        }
        self.last_scan = Some(Instant::now());
        ensure_hotspot();
        let mut cmd = std::process::Command::new("arp");
        cmd.arg("-a");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let Ok(out) = cmd.output() else { return };
        let probe = ureq::AgentBuilder::new()
            .timeout(Duration::from_millis(800))
            .build();
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let Some(ip) = line.split_whitespace().next() else {
                continue;
            };
            if !ip.starts_with("192.168.137.") || ip.ends_with(".1") || ip.ends_with(".255") {
                continue;
            }
            let base = format!("http://{ip}");
            if base == self.base {
                continue;
            }
            // Pet answers GET /api/state with 404 + JSON {"ok":false}.
            let resp = match probe.get(&format!("{base}/api/state")).call() {
                Ok(r) | Err(ureq::Error::Status(_, r)) => Some(r),
                Err(_) => None,
            };
            let hit = resp
                .and_then(|r| r.into_json::<Value>().ok())
                .is_some_and(|v| v.get("ok").is_some());
            if hit {
                crate::log(&format!("pet found at {base} (was {})", self.base));
                self.base = base;
                return;
            }
        }
    }

    /// Album art over the raw link (never HTTP: a big JSON body crashed the robot).
    pub fn send_art(&self, raw: &[u8]) -> bool {
        send_raw(b'A', raw).unwrap_or(false)
    }

    pub fn send_claude(&self, state: &str, project: &str) -> bool {
        self.post(
            "/api/claude",
            &json!({ "state": state, "project": project }),
        )
        .is_ok()
    }

    /// (hype level, pomodoro focus minutes) from the pet's settings.
    pub fn settings(&self) -> Option<(u8, u64)> {
        let v: Value = self
            .agent
            .get(&format!("{}/api/settings", self.base))
            .call()
            .ok()?
            .into_json()
            .ok()?;
        Some((
            v["hype"].as_u64().unwrap_or(1) as u8,
            v["pomo_focus"].as_u64().unwrap_or(25),
        ))
    }
}
