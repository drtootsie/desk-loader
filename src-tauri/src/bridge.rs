use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;
use tiny_http::{Response, Server};
use url::Url;

/// Start a localhost-only HTTP bridge so Ubuntu in WSL2 can open URLs in the host browser or Desk Loader:
///   curl "http://127.0.0.1:47890/open?url=https://github.com&target=browser"
pub fn start_bridge(app: AppHandle, port: u16) {
    std::thread::spawn(move || {
        let addr = format!("127.0.0.1:{port}");
        let server = match Server::http(&addr) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("[desk-loader] bridge failed on {addr}: {e}");
                return;
            }
        };

        for request in server.incoming_requests() {
            let raw_url = format!("http://127.0.0.1{}", request.url());
            let parsed = Url::parse(&raw_url).ok();

            if let Some(u) = parsed {
                if u.path() == "/health" {
                    let _ = request.respond(Response::from_string("ok"));
                    continue;
                }
                if u.path() == "/open" {
                    let target_url = u
                        .query_pairs()
                        .find(|(k, _)| k == "url")
                        .map(|(_, v)| v.to_string());
                    let target_mode = u
                        .query_pairs()
                        .find(|(k, _)| k == "target")
                        .map(|(_, v)| v.to_string())
                        .unwrap_or_else(|| "browser".into());

                    if let Some(dest) = target_url {
                        if target_mode == "shell" {
                            let _ = crate::open_url_window(&app, "quick-web", "Quick Web", &dest, None);
                        } else {
                            let _ = app.opener().open_url(&dest, None::<&str>);
                        }
                        let _ = request.respond(Response::from_string("opened"));
                        continue;
                    }
                }
            }

            let _ = request.respond(Response::from_string("bad request").with_status_code(400));
        }
    });
}
