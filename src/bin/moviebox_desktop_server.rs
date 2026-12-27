#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[tokio::main]
async fn main() -> std::io::Result<()> {
    moviebox_tui::desktop_server::run_cli().await
}
