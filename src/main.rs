//! emdpcpp: a terminal client for Echo Music Daemon, after ncmpcpp.

mod api;
mod app;
mod config;
mod net;
mod rules;
mod ui;

use std::time::Duration;

use anyhow::Result;
use crossterm::event::EventStream;
use futures::StreamExt;
use ratatui::DefaultTerminal;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use crate::app::App;
use crate::net::Msg;

#[tokio::main]
async fn main() -> Result<()> {
    let config = config::load()?;
    let api = api::Api::new(&config.host, config.port, config.token)?;
    let (tx, rx) = unbounded_channel();
    net::spawn_events(api.clone(), tx.clone());
    let app = App::new(api, tx);

    let mut terminal = ratatui::init();
    let result = run(&mut terminal, app, rx).await;
    ratatui::restore();
    result
}

async fn run(terminal: &mut DefaultTerminal, mut app: App, mut rx: UnboundedReceiver<Msg>) -> Result<()> {
    let mut keys = EventStream::new();
    // Moves the clock and progress bar along while playing.
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    loop {
        terminal.draw(|f| ui::draw(f, &mut app))?;
        tokio::select! {
            ev = keys.next() => match ev {
                Some(Ok(ev)) => app.on_event(ev),
                Some(Err(e)) => return Err(e.into()),
                None => return Ok(()),
            },
            Some(msg) = rx.recv() => {
                app.on_msg(msg);
                while let Ok(msg) = rx.try_recv() {
                    app.on_msg(msg);
                }
            }
            _ = tick.tick() => {}
        }
        if app.quit {
            return Ok(());
        }
    }
}
