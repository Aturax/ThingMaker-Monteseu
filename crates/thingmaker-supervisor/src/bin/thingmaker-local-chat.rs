//! A Local Models chat as its own program, for tests: the desktop runs the
//! same agent from its own executable (`--thingmaker-local-chat`). With
//! `--thingmaker-local-image` it is the image agent instead.

fn main() {
    if std::env::args().nth(1).as_deref() == Some(thingmaker_supervisor::agents::local::images::IMAGE_ARG) {
        if let Err(error) = thingmaker_supervisor::agents::local::images::run_agent() {
            eprintln!("thingmaker-local-image: {error}");
            std::process::exit(1);
        }
        return;
    }
    if std::env::args().nth(1).as_deref() == Some(thingmaker_supervisor::agents::local::images_mcp::MCP_ARG) {
        if let Err(error) = thingmaker_supervisor::agents::local::images_mcp::run_server() {
            eprintln!("thingmaker-local-images: {error}");
            std::process::exit(1);
        }
        return;
    }
    if let Err(error) = thingmaker_supervisor::agents::local::chat_agent::run() {
        eprintln!("thingmaker-local-chat: {error}");
        std::process::exit(1);
    }
}
