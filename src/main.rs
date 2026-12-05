use anyhow::Context;
use clap::Parser;
use std::process::ExitCode;
use std::time::Duration;
use time::OffsetDateTime;
use tlog::cli::commands::{Cli, Command};
use tlog::cli::config_command::handle_config_command;
use tlog::cli::project_command::handle_project_command;
use tlog::core::clipboard::system_clipboard::SystemClipboard;
use tlog::core::config::Config;
use tlog::core::diagnostic;
use tlog::core::time_format::TimeFormat;
use tlog::core::tracking::Tracking;
use tlog::db::database::Database;
use tlog::db::project_repository::ProjectRepository;
use tlog::model::session::Session;
use tlog::tui::terminal_user_interface::TerminalUserInterface;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {}", diagnostic::report(&error));
            ExitCode::FAILURE
        }
    }
}

fn run() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let database = Database::new().context("Could not open application database")?;
    database.init().with_context(|| {
        format!(
            "Could not initialize database {}",
            database.connection().path().unwrap_or("<memory>")
        )
    })?;

    let Some(command) = cli.command else {
        let config = Config::load_if_exists().context("Could not load configuration")?;
        let require_settings_save = config.is_none();
        let config = config.unwrap_or_default();
        let clipboard = Box::new(SystemClipboard::new().context("Could not initialize clipboard")?);
        let mut tui = TerminalUserInterface::new_with_config(
            database.connection(),
            clipboard,
            config,
            require_settings_save,
        )
        .context("Could not initialize terminal interface")?;

        ratatui::run(|terminal| tui.run(terminal))?;

        return Ok(());
    };

    let config = Config::get().context("Could not load configuration")?;

    match command {
        Command::Project { command } => {
            let mut stdout = std::io::stdout();
            let project_repository = ProjectRepository::new(database.connection());
            handle_project_command(command, &project_repository, &mut stdout)
                .context("Could not execute project command")?;
        }
        Command::Start { project_id } => {
            let tracking = Tracking::new(database.connection());
            tracking
                .start(project_id)
                .with_context(|| format!("Could not start tracking project {project_id}"))?;
        }
        Command::Stop { project_id } => {
            let tracking = Tracking::new(database.connection());
            tracking
                .stop(project_id)
                .with_context(|| format!("Could not stop tracking project {project_id}"))?;
        }
        Command::Set {
            project_id,
            date,
            duration,
        } => {
            let tracking = Tracking::new(database.connection());
            let query_date = date.unwrap_or_else(|| OffsetDateTime::now_utc().date());

            tracking
                .set(project_id, query_date, duration)
                .with_context(|| {
                    format!("Could not set time for project {project_id} on {query_date}")
                })?;
        }
        Command::Reset { project_id, date } => {
            let tracking = Tracking::new(database.connection());
            tracking
                .reset(project_id, date)
                .with_context(|| format!("Could not reset project {project_id} on {date}"))?;
        }
        Command::List { date } => {
            const BOLD: &str = "\x1b[1m";
            const RESET: &str = "\x1b[0m";

            let tracking = Tracking::new(database.connection());
            let mut total = Duration::ZERO;
            let query_date = date.unwrap_or_else(|| OffsetDateTime::now_utc().date());
            let time_format = config.time_format();

            tracking
                .list_all_sessions(query_date, None)
                .with_context(|| format!("Could not list sessions on {query_date}"))?
                .iter()
                .for_each(|session| {
                    total += session.duration;
                    print_session(session, time_format);
                });

            let duration = time_format.format(total);

            println!("{BOLD}{duration:10}      Total{RESET}");
        }
        Command::Config { command } => handle_config_command(command, &database, &config)?,
    }

    Ok(())
}

fn print_session(session: &Session, time_format: TimeFormat) {
    const LIGHT_GRAY: &str = "\x1b[90m";
    const BOLD: &str = "\x1b[1m";
    const RESET: &str = "\x1b[0m";

    let project = &session.project;
    let mut duration = time_format.format(session.duration);

    if session.is_started {
        duration.push('*');
    }

    println!("{BOLD}{duration:10}{RESET}  {LIGHT_GRAY}{project}{RESET}");
}
