//! Contract tests: what the CLI puts on the wire, and whether that covers the
//! API.
//!
//! A tiny HTTP/1.1 server records every request the binary makes; each
//! command in [`ROUTES`] is run against it and its method, path and query
//! string are compared verbatim. The same table carries the OpenAPI path
//! template each command implements, and [`every_api_operation_has_a_command`]
//! checks that table against `tests/openapi.json`, exported from the API
//! repository (see `.github/workflows/openapi-sync.yml`). A route added to the
//! API therefore fails this suite until the CLI learns it.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};
use std::thread;

#[derive(Clone, Debug)]
struct Recorded {
    method: String,
    /// Path plus query string, exactly as sent.
    target: String,
    /// Lower-cased header names.
    headers: Vec<(String, String)>,
    body: String,
}

impl Recorded {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

/// A recording stand-in for the API. Answers JSON everywhere except the two
/// text endpoints, and 403 under `/api/v1/forbidden`.
struct MockApi {
    url: String,
    log: Arc<Mutex<Vec<Recorded>>>,
}

impl MockApi {
    fn start() -> MockApi {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}", listener.local_addr().unwrap());
        let log = Arc::new(Mutex::new(Vec::new()));
        let sink = log.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                let sink = sink.clone();
                thread::spawn(move || serve(stream, sink));
            }
        });
        MockApi { url, log }
    }

    fn last(&self) -> Recorded {
        self.log
            .lock()
            .unwrap()
            .last()
            .cloned()
            .expect("the CLI made no request")
    }
}

fn serve(mut stream: TcpStream, log: Arc<Mutex<Vec<Recorded>>>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("").to_string();

    let mut headers = Vec::new();
    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            let k = k.trim().to_ascii_lowercase();
            let v = v.trim().to_string();
            if k == "content-length" {
                content_length = v.parse().unwrap_or(0);
            }
            headers.push((k, v));
        }
    }
    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body).expect("request body");
    }

    let path = target.split('?').next().unwrap_or("").to_string();
    let (status, content_type, payload) = match path.as_str() {
        "/api/v1/metrics" => (
            "200 OK",
            "text/plain; version=0.0.4",
            "rm_up 1\n".to_string(),
        ),
        "/api/v1/admin/usage-history/export" => {
            ("200 OK", "text/csv", "a,b\n1,2\n3,4\n".to_string())
        }
        p if p.starts_with("/api/v1/forbidden") => (
            "403 Forbidden",
            "application/json",
            r#"{"error":"Forbidden","detail":"missing scope"}"#.to_string(),
        ),
        p => (
            "200 OK",
            "application/json",
            format!(r#"{{"ok":true,"path":"{p}"}}"#),
        ),
    };

    // Record before answering, so the entry exists by the time the CLI exits.
    log.lock().unwrap().push(Recorded {
        method,
        target,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    });

    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    stream.write_all(response.as_bytes()).ok();
    stream.flush().ok();
}

/// Runs the built binary against the mock with an API key, and nothing
/// else ReportMate-related in its environment.
fn reportmateutil(api: &MockApi, args: &[&str]) -> Output {
    reportmateutil_env(
        api,
        args,
        &[("REPORTMATE_API_KEY", "rm_fixture_not_a_real_key")],
    )
}

fn reportmateutil_env(api: &MockApi, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_reportmateutil"));
    for key in [
        "REPORTMATE_API_URL",
        "REPORTMATE_API_KEY",
        "REPORTMATE_TOKEN",
        "REPORTMATE_PASSPHRASE",
        "REPORTMATE_INTERNAL_SECRET",
    ] {
        cmd.env_remove(key);
    }
    cmd.env("REPORTMATE_NO_DISCOVERY", "1");
    cmd.env("REPORTMATE_API_URL", &api.url);
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.args(args).output().expect("run reportmateutil")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// One CLI invocation and the request it must produce.
struct Route {
    args: &'static [&'static str],
    method: &'static str,
    /// Path and query, byte for byte.
    target: &'static str,
    /// The OpenAPI path this command implements.
    template: &'static str,
}

macro_rules! route {
    ([$($arg:expr),* $(,)?] => $method:literal $target:literal as $template:literal) => {
        Route { args: &[$($arg),*], method: $method, target: $target, template: $template }
    };
}

/// Every command, with the exact wire request it stands for. Keep this in
/// step with `src/cli.rs`; the parity test keeps it in step with the API.
const ROUTES: &[Route] = &[
    // Devices
    route!(["devices", "--limit", "5", "--offset", "10", "--include-archived"]
        => "GET" "/api/v1/devices?limit=5&offset=10&includeArchived=true" as "/api/v1/devices"),
    route!(["device", "SER1"] => "GET" "/api/v1/device/SER1" as "/api/v1/device/{serial_number}"),
    route!(["device", "SER1", "--module", "installs"]
        => "GET" "/api/v1/device/SER1/modules/installs" as "/api/v1/device/{serial_number}/modules/{module_name}"),
    route!(["device", "SER1", "module", "hardware"]
        => "GET" "/api/v1/device/SER1/modules/hardware" as "/api/v1/device/{serial_number}/modules/{module_name}"),
    route!(["device", "SER1", "info"] => "GET" "/api/v1/device/SER1/info" as "/api/v1/device/{serial_number}/info"),
    route!(["device", "SER1", "events", "--limit", "3", "--type", "error"]
        => "GET" "/api/v1/device/SER1/events?limit=3&type=error" as "/api/v1/device/{serial_number}/events"),
    route!(["device", "SER1", "installs-log"]
        => "GET" "/api/v1/device/SER1/installs/log" as "/api/v1/device/{serial_number}/installs/log"),
    route!(["device", "SER1", "log", "munki"]
        => "GET" "/api/v1/device/SER1/logs/munki" as "/api/v1/device/{serial_number}/logs/{tool}"),
    route!(["device", "SER1", "usage", "--days", "30", "--app", "Adobe Photoshop"]
        => "GET" "/api/v1/device/SER1/applications/usage/history?days=30&appName=Adobe%20Photoshop"
        as "/api/v1/device/{serial_number}/applications/usage/history"),
    route!(["device", "SER1", "archive"] => "PATCH" "/api/v1/device/SER1/archive" as "/api/v1/device/{serial_number}/archive"),
    route!(["device", "SER1", "unarchive"] => "PATCH" "/api/v1/device/SER1/unarchive" as "/api/v1/device/{serial_number}/unarchive"),
    route!(["device", "SER1", "delete", "--confirm"] => "DELETE" "/api/v1/device/SER1?confirm=true" as "/api/v1/device/{serial_number}"),
    route!(["archive", "SER2"] => "PATCH" "/api/v1/device/SER2/archive" as "/api/v1/device/{serial_number}/archive"),
    route!(["delete", "SER2", "--confirm"] => "DELETE" "/api/v1/device/SER2?confirm=true" as "/api/v1/device/{serial_number}"),
    // A path argument stays one path segment
    route!(["device", "../admin/orphans", "info"]
        => "GET" "/api/v1/device/..%2Fadmin%2Forphans/info" as "/api/v1/device/{serial_number}/info"),
    // Fleet module reports
    route!(["module", "hardware", "--include-archived", "--limit", "50", "--offset", "5"]
        => "GET" "/api/v1/hardware?includeArchived=true&limit=50&offset=5" as "/api/v1/hardware"),
    route!(["module", "installs"] => "GET" "/api/v1/installs" as "/api/v1/installs"),
    route!(["module", "installs/full", "--param", "foo=bar"] => "GET" "/api/v1/installs/full?foo=bar" as "/api/v1/installs/full"),
    route!(["module", "installs/filters"] => "GET" "/api/v1/installs/filters" as "/api/v1/installs/filters"),
    route!(["module", "network", "--limit", "1000"] => "GET" "/api/v1/network?limit=1000" as "/api/v1/network"),
    route!(["module", "security"] => "GET" "/api/v1/security" as "/api/v1/security"),
    route!(["module", "management"] => "GET" "/api/v1/management" as "/api/v1/management"),
    route!(["module", "inventory"] => "GET" "/api/v1/inventory" as "/api/v1/inventory"),
    route!(["module", "system"] => "GET" "/api/v1/system" as "/api/v1/system"),
    route!(["module", "peripherals"] => "GET" "/api/v1/peripherals" as "/api/v1/peripherals"),
    route!(["module", "identity"] => "GET" "/api/v1/identity" as "/api/v1/identity"),
    route!(["dashboard", "--events-limit", "50", "--include-archived"]
        => "GET" "/api/v1/dashboard?eventsLimit=50&includeArchived=true" as "/api/v1/dashboard"),
    route!(["certificates", "--search", "acme", "--status", "expiring", "--limit", "20"]
        => "GET" "/api/v1/security/certificates?search=acme&status=expiring&limit=20" as "/api/v1/security/certificates"),
    route!(["logs", "munki", "--levels", "error,warning", "--platform", "macos", "--file", "run.log",
            "--grep", "timed out", "--summary", "--max-lines-per-device", "50", "--include-archived",
            "--limit", "10", "--offset", "0"]
        => "GET" "/api/v1/management/logs/munki?levels=error%2Cwarning&platform=macos&file=run.log&q=timed%20out&summary=true&maxLinesPerDevice=50&includeArchived=true&limit=10&offset=0"
        as "/api/v1/management/logs/{tool}"),
    route!(["certificates", "--class", "actionable"]
        => "GET" "/api/v1/security/certificates?search=&status=all&class=actionable" as "/api/v1/security/certificates"),
    // System reports
    route!(["system", "services", "--service", "ssh", "--application", "Zoom", "--service-name", "a,b", "--service-name", "c",
            "--application-name", "Zoom", "--versions", "1.0", "--states", "running", "--startups", "auto",
            "--freshness", "fresh", "--max-age-hours", "48", "--platform", "windows", "--usages", "lab", "--catalogs", "prod",
            "--areas", "Design", "--fleets", "Lab", "--locations", "North", "--rooms", "101",
            "--inventory-states", "storage", "--include-archived", "--search", "x", "--limit", "5", "--offset", "1"]
        => "GET" "/api/v1/system/services?service=ssh&application=Zoom&serviceNames=%5B%22a%2Cb%22%2C%22c%22%5D&applicationNames=%5B%22Zoom%22%5D&versions=1.0&states=running&startups=auto&freshness=fresh&maxAgeHours=48&platform=windows&usages=lab&catalogs=prod&areas=Design&fleets=Lab&locations=North&rooms=101&inventoryStates=storage&includeArchived=true&search=x&limit=5&offset=1"
        as "/api/v1/system/services"),
    route!(["system", "updates", "--update", "KB1", "--cve", "CVE-2026-0001", "--states", "pending", "--security-only",
            "--deferred", "no", "--reboot-required", "--min-age-days", "14"]
        => "GET" "/api/v1/system/updates?updates=%5B%22KB1%22%5D&cves=%5B%22CVE-2026-0001%22%5D&states=pending&securityOnly=true&deferred=no&rebootRequired=true&minAgeDays=14"
        as "/api/v1/system/updates"),
    route!(["system", "background", "--item", "launchd:com.example", "--enabled", "enabled", "--last-runs", "failed",
            "--origins", "thirdParty", "--kinds", "launchd"]
        => "GET" "/api/v1/system/background?items=%5B%22launchd%3Acom.example%22%5D&enabled=enabled&lastRuns=failed&origins=thirdParty&kinds=launchd"
        as "/api/v1/system/background"),
    route!(["system", "binaries", "--item", "binary:httpd", "--categories", "server", "--sources", "homebrew", "--running", "yes", "--versions", "2.4"]
        => "GET" "/api/v1/system/binaries?items=%5B%22binary%3Ahttpd%22%5D&categories=server&sources=homebrew&running=yes&versions=2.4"
        as "/api/v1/system/binaries"),
    route!(["system", "extensions", "--item", "helper:x", "--activations", "activated", "--signatures", "unsigned",
            "--managed", "no", "--team-ids", "ABC", "--kinds", "helper"]
        => "GET" "/api/v1/system/extensions?items=%5B%22helper%3Ax%22%5D&activations=activated&signatures=unsigned&managed=no&teamIds=ABC&kinds=helper"
        as "/api/v1/system/extensions"),
    route!(["system", "filters", "services", "--rooms", "101"] => "GET" "/api/v1/system/services/filters?rooms=101" as "/api/v1/system/services/filters"),
    route!(["system", "filters", "updates", "--platform", "macos"] => "GET" "/api/v1/system/updates/filters?platform=macos" as "/api/v1/system/updates/filters"),
    route!(["system", "filters", "background"] => "GET" "/api/v1/system/background/filters" as "/api/v1/system/background/filters"),
    route!(["system", "filters", "binaries"] => "GET" "/api/v1/system/binaries/filters" as "/api/v1/system/binaries/filters"),
    route!(["system", "filters", "extensions"] => "GET" "/api/v1/system/extensions/filters" as "/api/v1/system/extensions/filters"),
    // Security, identity and management reports
    route!(["security", "vulnerabilities", "--view", "summary", "--cve", "CVE-2026-0001", "--statuses", "open",
            "--severities", "critical", "--exploited", "yes"]
        => "GET" "/api/v1/security/vulnerabilities?view=summary&cves=%5B%22CVE-2026-0001%22%5D&statuses=open&severities=critical&exploited=yes"
        as "/api/v1/security/vulnerabilities"),
    route!(["security", "detections", "--days", "7", "--vendors", "v", "--categories", "c", "--severities", "high", "--statuses", "active"]
        => "GET" "/api/v1/security/detections?days=7&vendors=v&categories=c&severities=high&statuses=active" as "/api/v1/security/detections"),
    route!(["security", "filters", "vulnerabilities", "--platform", "macos", "--include-archived"]
        => "GET" "/api/v1/security/vulnerabilities/filters?platform=macos&includeArchived=true" as "/api/v1/security/vulnerabilities/filters"),
    route!(["security", "filters", "detections"] => "GET" "/api/v1/security/detections/filters" as "/api/v1/security/detections/filters"),
    route!(["identity", "posture", "--views", "a,b", "--platform", "macos", "--limit", "10"]
        => "GET" "/api/v1/identity/posture?views=a%2Cb&platform=macos&limit=10" as "/api/v1/identity/posture"),
    route!(["management", "profiles", "--kind", "preference", "--identifier", "com.example", "--preference-key", "k", "--states", "installed"]
        => "GET" "/api/v1/management/profiles?kind=preference&identifiers=%5B%22com.example%22%5D&preferenceKey=k&states=installed"
        as "/api/v1/management/profiles"),
    route!(["management", "profile-filters", "--include-archived"]
        => "GET" "/api/v1/management/profiles/filters?includeArchived=true" as "/api/v1/management/profiles/filters"),
    route!(["management", "logs", "--hours", "168", "--tool", "installs", "--level", "error", "--message", "a1", "--platform", "macOS"]
        => "GET" "/api/v1/management/logs/fleet?hours=168&tool=installs&level=error&message=a1&platform=macOS" as "/api/v1/management/logs/fleet"),
    // Dashboard insights
    route!(["insights", "all", "--platform", "macOS", "--include-archived"]
        => "GET" "/api/v1/dashboard/insights?platform=macOS&includeArchived=true" as "/api/v1/dashboard/insights"),
    route!(["insights", "card", "osCurrency", "--platform", "Windows"]
        => "GET" "/api/v1/dashboard/insights/osCurrency?platform=Windows" as "/api/v1/dashboard/insights/{card}"),
    route!(["insights", "app-usage", "--days", "7", "--usages", "lab", "--catalogs", "prod"]
        => "GET" "/api/v1/dashboard/insights/appUsage?usages=lab&catalogs=prod&days=7" as "/api/v1/dashboard/insights/appUsage"),
    route!(["insights", "tool-log-devices", "installs", "--level", "warning", "--hours", "48"]
        => "GET" "/api/v1/dashboard/insights/managementToolLogs/devices?tool=installs&level=warning&hours=48"
        as "/api/v1/dashboard/insights/managementToolLogs/devices"),
    // Inventory state
    route!(["inventory-state", "get"] => "GET" "/api/v1/inventory-state" as "/api/v1/inventory-state"),
    route!(["inventory-state", "set", r#"{"devices":[{"serialNumber":"X","state":"storage"}]}"#]
        => "PUT" "/api/v1/inventory-state" as "/api/v1/inventory-state"),
    // Applications
    route!(["apps", "usage-aggregate", "2026-12-01"]
        => "GET" "/api/v1/applications/usage/aggregate?day=2026-12-01" as "/api/v1/applications/usage/aggregate"),
    route!(["apps", "list", "--names", "Zoom,Slack", "--publishers", "Zoom", "--search", "zo", "--size-min", "100",
            "--usages", "lab", "--platforms", "macos", "--load-all", "--limit", "10", "--device-limit", "100"]
        => "GET" "/api/v1/applications?applicationNames=Zoom%2CSlack&publishers=Zoom&search=zo&sizeMin=100&usages=lab&platforms=macos&loadAll=true&limit=10&deviceLimit=100"
        as "/api/v1/applications"),
    route!(["apps", "list", "--devices", "Lab-01", "--categories", "Design", "--versions", "1.0",
            "--installed-from", "2026-01-01", "--installed-to", "2026-12-01", "--size-max", "9"]
        => "GET" "/api/v1/applications?deviceNames=Lab-01&categories=Design&versions=1.0&installDateFrom=2026-01-01&installDateTo=2026-12-01&sizeMax=9"
        as "/api/v1/applications"),
    route!(["apps", "filters", "--include-archived"] => "GET" "/api/v1/applications/filters?includeArchived=true" as "/api/v1/applications/filters"),
    route!(["applications", "usage", "--days", "90", "--names", "Zoom", "--min-hours", "1.5", "--min-launches", "2",
            "--catalogs", "prod", "--rooms", "101"]
        => "GET" "/api/v1/applications/usage?days=90&applicationNames=Zoom&minHours=1.5&minLaunches=2&catalogs=prod&rooms=101"
        as "/api/v1/applications/usage"),
    route!(["apps", "by-device", "Zoom", "--days", "7", "--locations", "North Van"]
        => "GET" "/api/v1/applications/usage/by-device?app=Zoom&days=7&locations=North%20Van" as "/api/v1/applications/usage/by-device"),
    route!(["apps", "distribution", "Zoom,Slack", "--areas", "Design", "--fleets", "Lab"]
        => "GET" "/api/v1/applications/distribution?applicationNames=Zoom%2CSlack&areas=Design&fleets=Lab" as "/api/v1/applications/distribution"),
    route!(["apps", "collection-health", "--fresh-days", "3", "--stale-days", "60"]
        => "GET" "/api/v1/applications/collection-health?freshDays=3&staleDays=60" as "/api/v1/applications/collection-health"),
    // Events
    route!(["events", "--limit", "20"] => "GET" "/api/v1/events?limit=20" as "/api/v1/events"),
    route!(["events", "--offset", "5", "--since", "2026-09-01", "--until", "2026-09-09", "--type", "warning"]
        => "GET" "/api/v1/events?offset=5&startDate=2026-09-01&endDate=2026-09-09&type=warning" as "/api/v1/events"),
    route!(["events", "failures", "--limit", "5", "--serial", "ABC", "--reason", "upload_aborted", "--hours", "24", "--outcome", "all"]
        => "GET" "/api/v1/events/failures?limit=5&serial=ABC&reason=upload_aborted&hours=24&outcome=all" as "/api/v1/events/failures"),
    route!(["events", "failures", "--offset", "5"] => "GET" "/api/v1/events/failures?offset=5" as "/api/v1/events/failures"),
    route!(["events", "payload", "12345"] => "GET" "/api/v1/events/12345/payload" as "/api/v1/events/{event_id}/payload"),
    route!(["events", "submit", r#"{"metadata":{"serialNumber":"X"}}"#] => "POST" "/api/v1/events" as "/api/v1/events"),
    // Health
    route!(["health"] => "GET" "/api/v1/health/live" as "/api/v1/health/live"),
    route!(["health", "--ready"] => "GET" "/api/v1/health/ready" as "/api/v1/health/ready"),
    route!(["health", "--full"] => "GET" "/api/v1/health" as "/api/v1/health"),
    route!(["auth-config"] => "GET" "/api/v1/auth/config" as "/api/v1/auth/config"),
    route!(["metrics"] => "GET" "/api/v1/metrics" as "/api/v1/metrics"),
    // API keys
    route!(["api-keys", "list"] => "GET" "/api/v1/admin/api-keys" as "/api/v1/admin/api-keys"),
    route!(["api-keys", "create", "ci", "--scope", "read", "--scope", "admin"] => "POST" "/api/v1/admin/api-keys" as "/api/v1/admin/api-keys"),
    route!(["api-keys", "revoke", "k1"] => "DELETE" "/api/v1/admin/api-keys/k1" as "/api/v1/admin/api-keys/{key_id}"),
    // Admin
    route!(["admin", "usage-history", "date-anomalies", "--floor", "2025-01-01", "--limit", "5"]
        => "GET" "/api/v1/admin/usage-history/date-anomalies?floor=2025-01-01&limit=5" as "/api/v1/admin/usage-history/date-anomalies"),
    route!(["admin", "usage-history", "integrity", "--days", "14", "--sample", "10"]
        => "GET" "/api/v1/admin/usage-history/integrity?days=14&sample=10" as "/api/v1/admin/usage-history/integrity"),
    route!(["admin", "usage-history", "export", "--from", "2026-08-01", "--to", "2026-09-01"]
        => "GET" "/api/v1/admin/usage-history/export?from=2026-08-01&to=2026-09-01" as "/api/v1/admin/usage-history/export"),
    route!(["admin", "usage-history", "reset-baseline", "--before", "2026-01-01", "--reason", "term reset"]
        => "POST" "/api/v1/admin/usage-history/reset-baseline?before=2026-01-01&reason=term%20reset" as "/api/v1/admin/usage-history/reset-baseline"),
    route!(["admin", "usage-history", "reset-baseline", "--before", "2026-01-01", "--device", "SER1", "--confirm"]
        => "POST" "/api/v1/admin/usage-history/reset-baseline?before=2026-01-01&device=SER1&confirm=true" as "/api/v1/admin/usage-history/reset-baseline"),
    route!(["admin", "usage-history", "cleanup", "--months", "12"]
        => "DELETE" "/api/v1/admin/usage-history/cleanup?months=12" as "/api/v1/admin/usage-history/cleanup"),
    route!(["admin", "cleanup-usage"] => "DELETE" "/api/v1/admin/usage-history/cleanup?months=18" as "/api/v1/admin/usage-history/cleanup"),
    route!(["admin", "installs", "clear-errors", "--days", "0", "--item-age-days", "3.5"]
        => "DELETE" "/api/v1/admin/installs/clear-errors?days=0&item_age_days=3.5" as "/api/v1/admin/installs/clear-errors"),
    route!(["admin", "clear-errors", "--days", "5"] => "DELETE" "/api/v1/admin/installs/clear-errors?days=5" as "/api/v1/admin/installs/clear-errors"),
    route!(["admin", "installs", "reclassify", "--batch", "500", "--limit", "1000"]
        => "POST" "/api/v1/admin/installs/reclassify?batch=500&limit=1000" as "/api/v1/admin/installs/reclassify"),
    route!(["admin", "certificates", "reclassify", "--batch", "50", "--limit", "100"]
        => "POST" "/api/v1/admin/security/certificates/reclassify?batch=50&limit=100" as "/api/v1/admin/security/certificates/reclassify"),
    route!(["admin", "orphans", "list", "--samples", "3"] => "GET" "/api/v1/admin/orphans?samples=3" as "/api/v1/admin/orphans"),
    route!(["admin", "orphans", "delete", "A", "B", "--confirm"]
        => "DELETE" "/api/v1/admin/orphans?device_ids=A%2CB&confirm=true" as "/api/v1/admin/orphans"),
    route!(["admin", "debug-database"] => "GET" "/api/v1/debug/database" as "/api/v1/debug/database"),
    // Settings
    route!(["settings", "get"] => "GET" "/api/v1/settings" as "/api/v1/settings"),
    route!(["settings", "set", r#"{"a":1}"#, "--updated-by", "rod"] => "PUT" "/api/v1/settings" as "/api/v1/settings"),
    route!(["settings", "discover", "--include-archived"]
        => "GET" "/api/v1/settings/inventory/discover?include_archived=true" as "/api/v1/settings/inventory/discover"),
    // Raw
    route!(["raw", "/"] => "GET" "/" as "/"),
    route!(["raw", "/api/v1/dashboard", "--param", "eventsLimit=1"] => "GET" "/api/v1/dashboard?eventsLimit=1" as "/api/v1/dashboard"),
    route!(["raw", "/api/v1/admin/installs/reclassify", "-X", "post"] => "POST" "/api/v1/admin/installs/reclassify" as "/api/v1/admin/installs/reclassify"),
    route!(["raw", "/api/v1/settings", "-X", "put", "-d", r#"{"b":2}"#] => "PUT" "/api/v1/settings" as "/api/v1/settings"),
];

/// Operations the API deliberately keeps out of its schema
/// (`include_in_schema=False`) that the CLI still reaches.
const NOT_IN_SPEC: &[(&str, &str)] = &[("GET", "/api/v1/metrics")];

#[test]
fn every_command_sends_the_documented_request() {
    let api = MockApi::start();
    let mut failures = Vec::new();
    for route in ROUTES {
        let output = reportmateutil(&api, route.args);
        if !output.status.success() {
            failures.push(format!(
                "{:?}: exit {} — {}",
                route.args,
                output.status,
                stderr(&output).trim()
            ));
            continue;
        }
        let sent = api.last();
        if sent.method != route.method || sent.target != route.target {
            failures.push(format!(
                "{:?}: sent {} {} but expected {} {}",
                route.args, sent.method, sent.target, route.method, route.target
            ));
        }
        if sent.header("x-api-key") != Some("rm_fixture_not_a_real_key") {
            failures.push(format!("{:?}: X-API-Key not sent", route.args));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

/// Operations that get no command. The change stream stays open and carries no
/// data, so there is nothing to print.
const NO_COMMAND: &[(&str, &str)] = &[("GET", "/api/v1/events/stream")];

#[test]
fn every_api_operation_has_a_command() {
    let spec: serde_json::Value =
        serde_json::from_str(include_str!("openapi.json")).expect("tests/openapi.json");
    let mut spec_ops: BTreeSet<(String, String)> = BTreeSet::new();
    for (path, item) in spec["paths"].as_object().expect("paths") {
        for method in item.as_object().expect("path item").keys() {
            if ["get", "post", "put", "patch", "delete"].contains(&method.as_str()) {
                spec_ops.insert((method.to_ascii_uppercase(), path.clone()));
            }
        }
    }
    let covered: BTreeSet<(String, String)> = ROUTES
        .iter()
        .map(|r| (r.method.to_string(), r.template.to_string()))
        .collect();
    for (method, path) in NO_COMMAND {
        spec_ops.remove(&(method.to_string(), path.to_string()));
    }
    let not_in_spec: BTreeSet<(String, String)> = NOT_IN_SPEC
        .iter()
        .map(|(m, p)| (m.to_string(), p.to_string()))
        .collect();

    let missing: Vec<_> = spec_ops.difference(&covered).collect();
    let stale: Vec<_> = covered
        .difference(&spec_ops)
        .filter(|op| !not_in_spec.contains(op))
        .collect();

    assert!(
        missing.is_empty(),
        "API operations with no CLI command (add a command and a ROUTES row):\n{}",
        missing
            .iter()
            .map(|(m, p)| format!("  {m:6} {p}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    assert!(
        stale.is_empty(),
        "CLI commands for operations the API no longer has:\n{}",
        stale
            .iter()
            .map(|(m, p)| format!("  {m:6} {p}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    assert!(
        spec_ops.len() >= 50,
        "spec looks truncated: {} operations",
        spec_ops.len()
    );
}

#[test]
fn post_and_put_bodies_are_the_documented_json() {
    let api = MockApi::start();

    assert!(reportmateutil(
        &api,
        &["api-keys", "create", "ci", "--scope", "read", "--scope", "admin"]
    )
    .status
    .success());
    let sent = api.last();
    let body: serde_json::Value = serde_json::from_str(&sent.body).expect("json body");
    assert_eq!(
        body,
        serde_json::json!({"client_id": "ci", "scopes": ["read", "admin"]})
    );
    assert!(sent
        .header("content-type")
        .unwrap_or("")
        .starts_with("application/json"));

    assert!(reportmateutil(
        &api,
        &["settings", "set", r#"{"a":1}"#, "--updated-by", "rod"]
    )
    .status
    .success());
    let sent = api.last();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&sent.body).unwrap(),
        serde_json::json!({"a": 1})
    );
    assert_eq!(sent.header("x-updated-by"), Some("rod"));

    let dir = std::env::temp_dir().join(format!("reportmate-routes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("payload.json");
    std::fs::write(&file, r#"{"metadata":{"serialNumber":"X"},"events":[]}"#).unwrap();
    let arg = format!("@{}", file.display());
    assert!(reportmateutil(&api, &["events", "submit", &arg])
        .status
        .success());
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&api.last().body).unwrap(),
        serde_json::json!({"metadata": {"serialNumber": "X"}, "events": []})
    );

    let output = reportmateutil(&api, &["settings", "set", "not json"]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("valid JSON"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn credentials_map_to_the_api_headers() {
    let api = MockApi::start();

    assert!(reportmateutil_env(
        &api,
        &["health"],
        &[("REPORTMATE_API_KEY", "rm_fixture_key")]
    )
    .status
    .success());
    let sent = api.last();
    assert_eq!(sent.header("x-api-key"), Some("rm_fixture_key"));
    assert_eq!(sent.header("authorization"), None);
    assert_eq!(sent.header("x-client-passphrase"), None);

    assert!(reportmateutil_env(
        &api,
        &["health"],
        &[("REPORTMATE_TOKEN", "fixture-bearer-token")]
    )
    .status
    .success());
    assert_eq!(
        api.last().header("authorization"),
        Some("Bearer fixture-bearer-token")
    );

    assert!(reportmateutil_env(
        &api,
        &["health"],
        &[("REPORTMATE_PASSPHRASE", "fixture-passphrase")]
    )
    .status
    .success());
    assert_eq!(
        api.last().header("x-client-passphrase"),
        Some("fixture-passphrase")
    );

    // Preference order: key beats token beats passphrase.
    assert!(reportmateutil_env(
        &api,
        &["health"],
        &[
            ("REPORTMATE_API_KEY", "rm_fixture_key"),
            ("REPORTMATE_TOKEN", "fixture-bearer-token"),
            ("REPORTMATE_PASSPHRASE", "fixture-passphrase")
        ]
    )
    .status
    .success());
    let sent = api.last();
    assert_eq!(sent.header("x-api-key"), Some("rm_fixture_key"));
    assert_eq!(sent.header("authorization"), None);

    assert!(reportmateutil_env(
        &api,
        &["settings", "get"],
        &[
            ("REPORTMATE_API_KEY", "rm_fixture_key"),
            ("REPORTMATE_INTERNAL_SECRET", "fixture-internal")
        ]
    )
    .status
    .success());
    assert_eq!(
        api.last().header("x-internal-secret"),
        Some("fixture-internal")
    );

    let output = reportmateutil_env(&api, &["health"], &[]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("no credential"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn api_errors_fail_with_the_upstream_status() {
    let api = MockApi::start();
    let output = reportmateutil(&api, &["raw", "/api/v1/forbidden"]);
    assert!(!output.status.success());
    let err = stderr(&output);
    assert!(err.contains("GET /api/v1/forbidden -> 403"), "{err}");
    assert!(err.contains("missing scope"), "{err}");
}

#[test]
fn text_endpoints_print_their_body_verbatim() {
    let api = MockApi::start();
    let output = reportmateutil(&api, &["metrics"]);
    assert!(output.status.success());
    assert_eq!(stdout(&output), "rm_up 1\n");

    let output = reportmateutil(
        &api,
        &[
            "admin",
            "usage-history",
            "export",
            "--from",
            "2026-08-01",
            "--to",
            "2026-09-01",
        ],
    );
    assert!(output.status.success());
    assert_eq!(stdout(&output), "a,b\n1,2\n3,4\n");

    let dir = std::env::temp_dir().join(format!("reportmate-export-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("august.csv");
    let output = reportmateutil(
        &api,
        &[
            "admin",
            "usage-history",
            "export",
            "--from",
            "2026-08-01",
            "--to",
            "2026-09-01",
            "--out",
            out.to_str().unwrap(),
        ],
    );
    assert!(output.status.success());
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "a,b\n1,2\n3,4\n");
    assert!(
        stderr(&output).contains("wrote 2 rows"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn json_output_is_the_api_body_pretty_printed() {
    let api = MockApi::start();
    let output = reportmateutil(&api, &["device", "SER1", "--output", "json"]);
    assert!(output.status.success());
    let value: serde_json::Value = serde_json::from_str(&stdout(&output)).expect("stdout is JSON");
    assert_eq!(value["path"], "/api/v1/device/SER1");
}

#[test]
fn destructive_commands_refuse_without_confirm() {
    let api = MockApi::start();
    for args in [
        &["device", "SER1", "delete"][..],
        &["admin", "orphans", "delete", "SER1"][..],
        &["inventory-state", "set", r#"{"devices":[],"replace":true}"#][..],
    ] {
        let output = reportmateutil(&api, args);
        assert!(!output.status.success(), "{args:?}");
        assert!(stderr(&output).contains("--confirm"), "{args:?}");
    }
    assert!(
        api.log.lock().unwrap().is_empty(),
        "no request may be sent without --confirm"
    );
}

/// Reports whose shared flags (inventory scope, freshness, paging) are run
/// from the spec itself instead of being spelled out row by row above.
const SHARED_FLAG_REPORTS: &[(&[&str], &str)] = &[
    (&["system", "services"], "/api/v1/system/services"),
    (&["system", "updates"], "/api/v1/system/updates"),
    (&["system", "background"], "/api/v1/system/background"),
    (&["system", "binaries"], "/api/v1/system/binaries"),
    (&["system", "extensions"], "/api/v1/system/extensions"),
    (
        &["system", "filters", "services"],
        "/api/v1/system/services/filters",
    ),
    (
        &["system", "filters", "updates"],
        "/api/v1/system/updates/filters",
    ),
    (
        &["system", "filters", "background"],
        "/api/v1/system/background/filters",
    ),
    (
        &["system", "filters", "binaries"],
        "/api/v1/system/binaries/filters",
    ),
    (
        &["system", "filters", "extensions"],
        "/api/v1/system/extensions/filters",
    ),
    (
        &["security", "vulnerabilities"],
        "/api/v1/security/vulnerabilities",
    ),
    (&["security", "detections"], "/api/v1/security/detections"),
    (
        &["security", "filters", "vulnerabilities"],
        "/api/v1/security/vulnerabilities/filters",
    ),
    (
        &["security", "filters", "detections"],
        "/api/v1/security/detections/filters",
    ),
    (&["identity", "posture"], "/api/v1/identity/posture"),
    (&["management", "profiles"], "/api/v1/management/profiles"),
    (
        &["insights", "card", "osCurrency"],
        "/api/v1/dashboard/insights/{card}",
    ),
    (
        &["insights", "app-usage"],
        "/api/v1/dashboard/insights/appUsage",
    ),
    (
        &["insights", "tool-log-devices", "installs"],
        "/api/v1/dashboard/insights/managementToolLogs/devices",
    ),
    (&["apps", "list"], "/api/v1/applications"),
    (&["apps", "usage"], "/api/v1/applications/usage"),
    (
        &["apps", "by-device", "Zoom"],
        "/api/v1/applications/usage/by-device",
    ),
    (
        &["apps", "distribution", "Zoom"],
        "/api/v1/applications/distribution",
    ),
    (
        &["apps", "collection-health"],
        "/api/v1/applications/collection-health",
    ),
    (&["certificates"], "/api/v1/security/certificates"),
];

/// The flag and a value for a query parameter shared between reports.
fn shared_flag(param: &str) -> Option<(&'static str, Option<&'static str>)> {
    Some(match param {
        "platform" => ("--platform", Some("macos")),
        "platforms" => ("--platforms", Some("macos")),
        "usages" => ("--usages", Some("a")),
        "catalogs" => ("--catalogs", Some("a")),
        "areas" => ("--areas", Some("a")),
        "fleets" => ("--fleets", Some("a")),
        "locations" => ("--locations", Some("a")),
        "rooms" => ("--rooms", Some("a")),
        "inventoryStates" => ("--inventory-states", Some("storage")),
        "includeArchived" => ("--include-archived", None),
        "freshness" => ("--freshness", Some("fresh")),
        "maxAgeHours" => ("--max-age-hours", Some("24")),
        "search" => ("--search", Some("a")),
        "limit" => ("--limit", Some("1")),
        "offset" => ("--offset", Some("1")),
        _ => return None,
    })
}

/// A parameter added to an existing operation is as invisible as a new route
/// without this: the operation is "covered" while the filter is unreachable.
#[test]
fn every_query_parameter_has_a_flag() {
    // `module NAME --param key=value` reaches anything on the plain reports.
    let passthrough: BTreeSet<&str> = ROUTES
        .iter()
        .filter(|r| r.args[0] == "module")
        .map(|r| r.template)
        .collect();
    let spec: serde_json::Value =
        serde_json::from_str(include_str!("openapi.json")).expect("tests/openapi.json");
    let api = MockApi::start();

    let mut sent: BTreeSet<(String, String, String)> = BTreeSet::new();
    let mut record = |method: &str, template: &str, target: &str| {
        for pair in target.split_once('?').map_or("", |(_, q)| q).split('&') {
            let name = pair.split('=').next().unwrap_or_default();
            sent.insert((method.into(), template.into(), name.into()));
        }
    };
    for r in ROUTES {
        record(r.method, r.template, r.target);
    }
    for (args, template) in SHARED_FLAG_REPORTS {
        let mut args = args.to_vec();
        for p in spec["paths"][template]["get"]["parameters"]
            .as_array()
            .unwrap_or_else(|| panic!("{template} is not in the spec"))
        {
            if let Some((flag, value)) = shared_flag(p["name"].as_str().unwrap()) {
                args.push(flag);
                args.extend(value);
            }
        }
        let output = reportmateutil(&api, &args);
        // A flag the command lacks is a usage error; the gap is named below.
        if output.status.success() {
            record("GET", template, &api.last().target);
        } else {
            eprintln!("{args:?}: {}", stderr(&output).trim());
        }
    }

    let mut missing = Vec::new();
    for (path, item) in spec["paths"].as_object().expect("paths") {
        if passthrough.contains(path.as_str()) {
            continue;
        }
        for (method, op) in item.as_object().expect("path item") {
            let method = method.to_ascii_uppercase();
            for p in op["parameters"].as_array().into_iter().flatten() {
                let name = p["name"].as_str().expect("parameter name");
                if p["in"] == "query"
                    && !sent.contains(&(method.clone(), path.clone(), name.to_string()))
                {
                    missing.push(format!("{method} {path} ?{name}"));
                }
            }
        }
    }
    assert!(
        missing.is_empty(),
        "query parameters no command sends (add a flag):\n  {}",
        missing.join("\n  ")
    );
}

/// The log root keys the API serves: the `Managed <Tool>` directory names, plus
/// `mdm` and `installer`.
const LOG_ROOTS: &[&str] = &[
    "installs",
    "bootstrap",
    "reports",
    "state",
    "encryption",
    "users",
    "utilities",
    "notifications",
    "mdm",
    "installer",
];

fn help(args: &[&str]) -> String {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_reportmateutil"))
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn log_help_and_readme_name_real_log_roots() {
    for args in [
        &["logs", "--help"][..],
        &["device", "SER1", "log", "--help"][..],
    ] {
        let text = help(args);
        for root in LOG_ROOTS {
            assert!(
                text.contains(root),
                "{args:?} help does not name the {root} root:\n{text}"
            );
        }
        for wrong in ["e.g. munki", "cimian, intune"] {
            assert!(
                !text.contains(wrong),
                "{args:?} help names {wrong}, which is not a root:\n{text}"
            );
        }
    }
    for line in include_str!("../README.md").lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let tool = match words.as_slice() {
            ["reportmateutil", "logs", tool, ..] => tool,
            ["reportmateutil", "device", _, "log", tool, ..] => tool,
            _ => continue,
        };
        assert!(
            LOG_ROOTS.contains(tool),
            "README example names an unknown log root: {line}"
        );
    }
}
