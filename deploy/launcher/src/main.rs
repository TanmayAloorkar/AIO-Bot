// The host runs `cargo run --release`. This fetches the newest build from GitHub and becomes the bot.
use std::io::{Error, Result};
use std::os::unix::{fs::PermissionsExt, process::CommandExt};
use std::process::Command;

const URL: &str = "https://github.com/TanmayAloorkar/AIO-Bot/releases/download/live/aio-bot.tar.gz";

fn run(c: &mut Command) -> Result<()> {
    let status = c.status()?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::other(format!("{c:?} failed: {status}")))
    }
}

fn update() -> Result<()> {
    std::fs::create_dir_all("update")?;
    run(Command::new("curl").args(["-fsSL", "--retry", "3", "--max-time", "300", "-o", "update/aio-bot.tar.gz", URL]))?;
    run(Command::new("tar").args(["-xzf", "update/aio-bot.tar.gz", "-C", "update"]))?;
    // A rename replaces the old program in one step, so a failed download never leaves half a bot.
    std::fs::rename("update/aio-bot", "aio-bot")?;
    std::fs::remove_file("update/aio-bot.tar.gz")
}

fn main() {
    match update() {
        Ok(()) => println!("starter: got the newest build"),
        Err(e) => eprintln!("starter: could not update, running the build already here: {e}"),
    }
    let bot = "./aio-bot";
    if let Err(e) = std::fs::set_permissions(bot, std::fs::Permissions::from_mode(0o755)) {
        eprintln!("cannot set run permission on {bot}: {e}");
    }
    let e = Command::new(bot).exec();
    eprintln!("cannot start {bot}: {e}");
    std::process::exit(1);
}
