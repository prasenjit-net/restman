mod app;
mod bootstrap;
mod cli;
mod model;
mod platform;
mod ui;

fn main() -> eframe::Result<()> {
    bootstrap::run()
}
