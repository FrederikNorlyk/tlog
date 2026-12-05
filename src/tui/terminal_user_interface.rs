use crate::core::clipboard::clipboard_backend::ClipboardBackend;
use crate::core::config::Config;
use crate::core::diagnostic;
use crate::tui::components::error_dialog::{ErrorDialog, ErrorDialogEvent};
use crate::tui::components::keybinds_dialog::{KeybindDialogEvent, KeybindsDialog};
use crate::tui::components::project_table::ProjectTable;
use crate::tui::components::session_table::SessionTable;
use anyhow::Context;
use crossterm::event;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind};
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, Clear, Paragraph};
use ratatui::{DefaultTerminal, Frame, buffer::Buffer, layout::Rect, widgets::Widget};
use rusqlite::Connection;
use std::time::{Duration, Instant};
use time::OffsetDateTime;

#[derive(Debug, Eq, PartialEq)]
enum ActiveWidget {
    SessionTable,
    ProjectTable,
}

pub struct TerminalUserInterface<'a> {
    exit: bool,
    session_table: SessionTable<'a>,
    project_table: ProjectTable<'a>,
    active_widget: ActiveWidget,
    active_overlay: Option<KeybindOverlay>,
    keybind_dialog: Option<KeybindsDialog<'a>>,
    error_dialog: Option<ErrorDialog>,
}

impl<'a> TerminalUserInterface<'a> {
    /// Returns a new TUI.
    ///
    /// # Errors
    ///
    /// If `SQLite` fails to query sessions.
    pub fn new(
        connection: &'a Connection,
        clipboard: Box<dyn ClipboardBackend>,
    ) -> anyhow::Result<Self> {
        let time_format = Config::get()?.time_format();
        let date = OffsetDateTime::now_utc().date();

        Ok(Self {
            session_table: SessionTable::new(connection, time_format, date, false, clipboard)?,
            project_table: ProjectTable::new(connection)?,
            exit: false,
            active_widget: ActiveWidget::SessionTable,
            active_overlay: None,
            keybind_dialog: None,
            error_dialog: None,
        })
    }

    /// Launches the terminal user interface.
    ///
    /// This method repeatedly renders the UI and waits for keyboard input.
    ///
    /// # Errors
    ///
    /// Returns an error if drawing to the terminal fails, or if reading an event
    /// from the terminal input fails.
    pub fn run(&mut self, terminal: &mut DefaultTerminal) -> anyhow::Result<()> {
        let tick_rate = Duration::from_secs(1);
        let issue_lookup_frame_rate = Duration::from_millis(250);
        let mut last_tick = Instant::now();
        let mut last_issue_lookup_frame = Instant::now();

        while !self.exit {
            terminal
                .draw(|frame| self.draw(frame))
                .context("Could not draw terminal interface")?;

            let timeout = if self.project_table.is_issue_lookup_pending() {
                issue_lookup_frame_rate.saturating_sub(last_issue_lookup_frame.elapsed())
            } else {
                tick_rate.saturating_sub(last_tick.elapsed())
            };

            if event::poll(timeout).context("Could not poll terminal input")? {
                self.handle_events()?;
            }

            if self.project_table.is_issue_lookup_pending()
                && last_issue_lookup_frame.elapsed() >= issue_lookup_frame_rate
            {
                self.tick_issue_lookup();
                last_issue_lookup_frame = Instant::now();
            }

            if last_tick.elapsed() >= tick_rate {
                self.tick();
                last_tick = Instant::now();
            }
        }

        Ok(())
    }

    fn tick(&mut self) {
        self.session_table.tick();
    }

    fn tick_issue_lookup(&mut self) {
        if let Err(error) = self.project_table.tick() {
            self.error_dialog = Some(ErrorDialog::new(diagnostic::report_without_backtrace(
                &error,
            )));
        }
    }

    fn draw(&mut self, frame: &mut Frame) {
        frame.render_widget(self, frame.area());
    }

    fn handle_events(&mut self) -> anyhow::Result<()> {
        match event::read().context("Could not read terminal input")? {
            // it's important to check that the event is a key press event as
            // crossterm also emits key release and repeat events on Windows.
            Event::Key(key_event) if key_event.kind == KeyEventKind::Press => {
                self.handle_key_event(key_event);
            }
            _ => {}
        }

        Ok(())
    }

    fn handle_key_event(&mut self, key_event: KeyEvent) {
        if let Some(error_dialog) = &mut self.error_dialog {
            if error_dialog.handle_key_event(key_event) == ErrorDialogEvent::Dismissed {
                self.error_dialog = None;
            }
            return;
        }

        if let Err(error) = self.handle_key_event_inner(key_event) {
            self.error_dialog = Some(ErrorDialog::new(diagnostic::report_without_backtrace(
                &error,
            )));
        }
    }

    fn handle_key_event_inner(&mut self, key_event: KeyEvent) -> anyhow::Result<()> {
        if self.project_table.is_issue_lookup_pending() {
            return Ok(());
        }

        if let Some(keybind_dialog) = &mut self.keybind_dialog {
            match keybind_dialog.handle_key_event(key_event) {
                KeybindDialogEvent::Closed => self.keybind_dialog = None,
                KeybindDialogEvent::Consumed => {}
            }
            return Ok(());
        } else if key_event.code == KeyCode::Char('?') {
            self.show_keybind_dialog_for_active_widget()?;
            return Ok(());
        }

        let result = match self.active_widget {
            ActiveWidget::SessionTable => self.session_table.handle_key_event(key_event)?,
            ActiveWidget::ProjectTable => self.project_table.handle_key_event(key_event)?,
        };

        match result {
            KeyEventResult::Unused => match key_event.code {
                KeyCode::Char('q' | 'Q') => self.exit = true,
                KeyCode::Char('1') => self.active_widget = ActiveWidget::ProjectTable,
                KeyCode::Char('2') => self.active_widget = ActiveWidget::SessionTable,
                _ => {}
            },
            KeyEventResult::Consumed => {
                self.active_overlay = None; // Hide any potential overlay
            }
            KeyEventResult::ShowKeybindOverlay { overlay } => {
                self.active_overlay = Some(overlay);
            }
        }

        Ok(())
    }

    fn show_keybind_dialog_for_active_widget(&mut self) -> anyhow::Result<()> {
        let keybinds = match self.active_widget {
            ActiveWidget::SessionTable => SessionTable::get_keybinds()?,
            ActiveWidget::ProjectTable => self.project_table.get_keybinds()?,
        };

        self.keybind_dialog = Some(KeybindsDialog::new(keybinds));

        Ok(())
    }
}

impl Widget for &mut TerminalUserInterface<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Fill(1), Constraint::Length(1)])
            .split(area);

        let main_area = chunks[0];

        let main_chunks = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Fill(1), Constraint::Fill(1)])
            .split(main_area);

        self.project_table.render(
            main_chunks[0],
            buf,
            self.active_widget == ActiveWidget::ProjectTable,
        );

        self.session_table.render(
            main_chunks[1],
            buf,
            self.active_widget == ActiveWidget::SessionTable,
        );

        let keybind_hint_area = chunks[1];

        let mut spans = match self.active_widget {
            ActiveWidget::ProjectTable => ProjectTable::get_keybinds_hint_text(),
            ActiveWidget::SessionTable => SessionTable::get_keybinds_hint_text(),
        };

        spans.extend([
            ". Use ".into(),
            "?".blue().bold(),
            " to show keybinds ".into(),
        ]);
        Paragraph::new(Line::from(spans)).render(keybind_hint_area, buf);

        let version_text = format!("v {}", env!("CARGO_PKG_VERSION"));
        let version_line = Line::from(version_text).yellow().right_aligned();
        Paragraph::new(version_line).render(keybind_hint_area, buf);

        if let Some(overlay) = &self.active_overlay {
            let overlay_area = Rect {
                x: area.x,
                y: area.bottom().saturating_sub(3),
                width: area.width,
                height: 3,
            };

            let paragraph_area = Rect {
                x: area.x,
                y: area.bottom().saturating_sub(2),
                width: area.width,
                height: 1,
            };

            let instructions = match overlay {
                KeybindOverlay::CopySession => Line::from(vec![
                    "c".blue().bold(),
                    " copy all info, ".into(),
                    "n".blue().bold(),
                    " copy name, ".into(),
                    "d".blue().bold(),
                    " copy description ".into(),
                    "t".blue().bold(),
                    " copy time ".into(),
                    "p".blue().bold(),
                    " copy project ".into(),
                ]),
            };

            Clear.render(overlay_area, buf);

            let block = Block::new().bg(Color::DarkGray);
            block.render(overlay_area, buf);

            Paragraph::new(instructions)
                .alignment(ratatui::layout::Alignment::Center)
                .render(paragraph_area, buf);
        }

        if let Some(keybind_dialog) = &mut self.keybind_dialog {
            keybind_dialog.render(area, buf);
        }

        if let Some(error_dialog) = &mut self.error_dialog {
            error_dialog.render(area, buf);
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum KeyEventResult {
    Unused,
    Consumed,
    ShowKeybindOverlay { overlay: KeybindOverlay },
}

#[derive(Debug, Eq, PartialEq)]
pub enum KeybindOverlay {
    CopySession,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::clipboard::mock_clipboard::MockClipboard;
    use crate::db::db_test_context::DBTestContext;
    use crate::db::event_repository::EventRepository;
    use crate::db::manual_session_repository::ManualSessionRepository;
    use crate::db::project_repository::ProjectRepository;
    use crate::model::event::EventType;
    use crate::model::ids::ProjectId;
    use crate::tui::render_test_util::RenderTestUtil;
    use crossterm::event::KeyModifiers;
    use std::time::Duration;

    fn initialize_context() -> DBTestContext {
        let context = DBTestContext::new().unwrap();
        let project_repository = ProjectRepository::new(context.connection());

        project_repository.insert("Project A", None).unwrap();

        project_repository
            .insert("Another project", Some("With a description"))
            .unwrap();

        project_repository
            .insert("One more", Some("With some other text"))
            .unwrap();

        let event_repository = EventRepository::new(context.connection());

        let now = OffsetDateTime::now_utc();
        let today = now.date();
        let mut timestamp = now;

        event_repository
            .insert(ProjectId(1), EventType::Start, timestamp)
            .unwrap();

        // 1 hour 30 min 30 seconds
        timestamp += Duration::from_secs(5430);

        event_repository
            .insert(ProjectId(1), EventType::Stop, timestamp)
            .unwrap();

        let manual_session_repository = ManualSessionRepository::new(context.connection());

        // 15 min = 900 sec
        manual_session_repository
            .upsert(ProjectId(2), today, Duration::from_mins(15))
            .unwrap();

        context
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    mod handle_key_event {
        use super::*;

        #[test]
        #[serial_test::serial]
        fn keybind_dialog() {
            let context = DBTestContext::new().unwrap();
            let mut tui = TerminalUserInterface::new(
                context.connection(),
                Box::new(MockClipboard::default()),
            )
            .unwrap();

            assert!(tui.keybind_dialog.is_none());
            tui.handle_key_event(key(KeyCode::Char('?')));
            assert!(tui.keybind_dialog.is_some());

            // Typing into the dialog keeps it open
            tui.handle_key_event(key(KeyCode::Char('j')));
            assert!(tui.keybind_dialog.is_some());
            // Pressing Esc closes the dialog
            tui.handle_key_event(key(KeyCode::Esc));
            assert!(tui.keybind_dialog.is_none());
        }

        #[test]
        #[serial_test::serial]
        fn active_widget() {
            let context = DBTestContext::new().unwrap();
            let mut tui = TerminalUserInterface::new(
                context.connection(),
                Box::new(MockClipboard::default()),
            )
            .unwrap();

            assert_eq!(tui.active_widget, ActiveWidget::SessionTable);
            tui.handle_key_event(key(KeyCode::Char('1')));
            assert_eq!(tui.active_widget, ActiveWidget::ProjectTable);
            tui.handle_key_event(key(KeyCode::Char('2')));
            assert_eq!(tui.active_widget, ActiveWidget::SessionTable);
        }

        #[test]
        #[serial_test::serial]
        fn quit() {
            let context = DBTestContext::new().unwrap();
            let mut tui = TerminalUserInterface::new(
                context.connection(),
                Box::new(MockClipboard::default()),
            )
            .unwrap();

            assert!(!tui.exit);
            tui.handle_key_event(key(KeyCode::Char('q')));
            assert!(tui.exit);

            tui.exit = false;
            tui.handle_key_event(key(KeyCode::Char('Q')));
            assert!(tui.exit);
        }
    }

    mod recoverable_errors {
        use super::*;
        use crate::core::config::Config;
        use crate::core::constants::CONFIG_DIR_ENV;
        use crate::core::issue_tracker::IssueTracker;
        use crate::db::project_repository::ProjectRepository;
        use std::ffi::OsString;

        struct TemporaryConfig {
            // Keeps the temporary configuration and acli binary alive for the test.
            #[allow(dead_code)]
            directory: tempfile::TempDir,
            previous_config_directory: Option<OsString>,
            previous_path: Option<OsString>,
        }

        impl TemporaryConfig {
            fn new(issue_tracker: Option<IssueTracker>) -> Self {
                let directory = tempfile::tempdir().unwrap();
                let config_directory = directory.path().join("config");
                let previous_config_directory = std::env::var_os(CONFIG_DIR_ENV);
                let previous_path = std::env::var_os("PATH");
                let binary_directory = directory.path().join("bin");
                std::fs::create_dir(&binary_directory).unwrap();

                #[allow(unsafe_code)]
                unsafe {
                    std::env::set_var(CONFIG_DIR_ENV, config_directory);
                    std::env::set_var("PATH", &binary_directory);
                }

                Config::set_issue_tracker(issue_tracker).unwrap();

                Self {
                    directory,
                    previous_config_directory,
                    previous_path,
                }
            }

            #[cfg(unix)]
            fn install_acli(&self, script: &str) {
                use std::os::unix::fs::PermissionsExt;

                let executable = self.directory.path().join("bin/acli");
                std::fs::write(&executable, script).unwrap();
                std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755))
                    .unwrap();
            }

            #[cfg(unix)]
            fn install_waiting_acli(&self) -> std::path::PathBuf {
                let release_file = self.directory.path().join("release-issue-lookup");
                let script = format!(
                    "#!/bin/sh\nwhile [ ! -f '{}' ]; do sleep 0.01; done\nprintf 'Key: PROJ-42\\nSummary: Fix login\\n'\n",
                    release_file.display()
                );
                self.install_acli(script.as_str());
                release_file
            }
        }

        impl Drop for TemporaryConfig {
            fn drop(&mut self) {
                #[allow(unsafe_code)]
                unsafe {
                    if let Some(previous) = &self.previous_config_directory {
                        std::env::set_var(CONFIG_DIR_ENV, previous);
                    } else {
                        std::env::remove_var(CONFIG_DIR_ENV);
                    }
                    if let Some(previous) = &self.previous_path {
                        std::env::set_var("PATH", previous);
                    } else {
                        std::env::remove_var("PATH");
                    }
                }
            }
        }

        fn render_text(tui: &mut TerminalUserInterface<'_>) -> String {
            let area = Rect::new(0, 0, 100, 20);
            let mut buffer = Buffer::empty(area);
            tui.render(area, &mut buffer);
            RenderTestUtil::flatten(&buffer)
        }

        fn wait_for_issue_lookup(tui: &mut TerminalUserInterface<'_>) {
            for _ in 0..1_000 {
                tui.tick_issue_lookup();
                if !tui.project_table.is_issue_lookup_pending() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            panic!("issue lookup did not finish");
        }

        #[test]
        #[serial_test::serial]
        fn recoverable_action_error_keeps_the_active_pane_and_form_values() {
            let _config = TemporaryConfig::new(None);
            let context = DBTestContext::new().unwrap();
            ProjectRepository::new(context.connection())
                .insert("Duplicate", None)
                .unwrap();
            let mut tui = TerminalUserInterface::new(
                context.connection(),
                Box::new(MockClipboard::default()),
            )
            .unwrap();

            tui.handle_key_event(key(KeyCode::Char('1')));
            tui.handle_key_event(key(KeyCode::Char('a')));
            for character in "Duplicate".chars() {
                tui.handle_key_event(key(KeyCode::Char(character)));
            }
            tui.handle_key_event(key(KeyCode::Tab));
            for character in "description to preserve".chars() {
                tui.handle_key_event(key(KeyCode::Char(character)));
            }

            tui.handle_key_event(key(KeyCode::Enter));
            assert_eq!(tui.active_widget, ActiveWidget::ProjectTable);
            let modal_text = render_text(&mut tui);
            assert!(modal_text.contains("Could not create project Duplicate"));
            assert!(modal_text.contains("UNIQUE constraint failed"));
            assert!(!modal_text.contains("Stack backtrace"));

            tui.handle_key_event(key(KeyCode::Esc));

            assert_eq!(tui.active_widget, ActiveWidget::ProjectTable);
            assert!(render_text(&mut tui).contains("description to preserve"));
        }

        #[cfg(unix)]
        #[test]
        #[serial_test::serial]
        fn jira_cli_failure_uses_the_error_modal_and_keeps_the_issue_form() {
            let config = TemporaryConfig::new(Some(IssueTracker::Jira { id_prefix: None }));
            config.install_acli("#!/bin/sh\nprintf 'Not authenticated\\n' >&2\nexit 1\n");
            let context = DBTestContext::new().unwrap();
            let mut tui = TerminalUserInterface::new(
                context.connection(),
                Box::new(MockClipboard::default()),
            )
            .unwrap();

            tui.handle_key_event(key(KeyCode::Char('1')));
            tui.handle_key_event(key(KeyCode::Char('a')));
            for character in "PROJ-42".chars() {
                tui.handle_key_event(key(KeyCode::Char(character)));
            }

            tui.handle_key_event(key(KeyCode::Enter));
            wait_for_issue_lookup(&mut tui);
            assert!(tui.error_dialog.is_some());
            let modal_text = render_text(&mut tui);
            assert!(modal_text.contains("Could not look up issue PROJ-42"));
            assert!(modal_text.contains("Not authenticated"));
            assert!(
                ProjectRepository::new(context.connection())
                    .list()
                    .unwrap()
                    .is_empty()
            );

            tui.handle_key_event(key(KeyCode::Enter));
            assert!(render_text(&mut tui).contains("PROJ-42"));
        }

        #[cfg(unix)]
        #[test]
        #[serial_test::serial]
        fn successful_jira_response_without_issue_key_does_not_create_project() {
            let config = TemporaryConfig::new(Some(IssueTracker::Jira { id_prefix: None }));
            config.install_acli(
                "#!/bin/sh\nprintf 'Key:   \\nSummary: Malformed response\\n'\nexit 0\n",
            );
            let context = DBTestContext::new().unwrap();
            let mut tui = TerminalUserInterface::new(
                context.connection(),
                Box::new(MockClipboard::default()),
            )
            .unwrap();

            tui.handle_key_event(key(KeyCode::Char('1')));
            tui.handle_key_event(key(KeyCode::Char('a')));
            for character in "PROJ-42".chars() {
                tui.handle_key_event(key(KeyCode::Char(character)));
            }

            tui.handle_key_event(key(KeyCode::Enter));
            wait_for_issue_lookup(&mut tui);
            assert!(tui.error_dialog.is_some());
            let modal_text = render_text(&mut tui);
            assert!(modal_text.contains("no issue key"));
            assert!(modal_text.contains("Malformed response"));
            assert!(
                ProjectRepository::new(context.connection())
                    .list()
                    .unwrap()
                    .is_empty()
            );
        }

        #[cfg(unix)]
        #[test]
        #[serial_test::serial]
        fn pending_jira_lookup_displays_dots_and_locks_the_application() {
            let config = TemporaryConfig::new(Some(IssueTracker::Jira { id_prefix: None }));
            let release_file = config.install_waiting_acli();
            let context = DBTestContext::new().unwrap();
            let mut tui = TerminalUserInterface::new(
                context.connection(),
                Box::new(MockClipboard::default()),
            )
            .unwrap();

            tui.handle_key_event(key(KeyCode::Char('1')));
            tui.handle_key_event(key(KeyCode::Char('a')));
            for character in "PROJ-42".chars() {
                tui.handle_key_event(key(KeyCode::Char(character)));
            }
            tui.handle_key_event(key(KeyCode::Enter));

            assert!(tui.project_table.is_issue_lookup_pending());
            let first_frame = render_text(&mut tui);
            assert!(first_frame.contains("Looking up issue."));

            for key_event in [
                key(KeyCode::Esc),
                key(KeyCode::Char('?')),
                key(KeyCode::Char('2')),
                key(KeyCode::Char('q')),
            ] {
                tui.handle_key_event(key_event);
            }

            assert_eq!(tui.active_widget, ActiveWidget::ProjectTable);
            assert!(tui.keybind_dialog.is_none());
            assert!(!tui.exit);
            assert!(render_text(&mut tui).contains("PROJ-42"));

            std::fs::write(release_file, "ready").unwrap();
            wait_for_issue_lookup(&mut tui);

            let projects = ProjectRepository::new(context.connection()).list().unwrap();
            assert_eq!(projects.len(), 1);
            assert_eq!(projects[0].name, "PROJ-42");
            assert_eq!(projects[0].description.as_deref(), Some("Fix login"));
            assert!(!tui.project_table.is_issue_lookup_pending());
            assert!(tui.error_dialog.is_none());
        }
    }

    mod render {
        use super::*;
        use crate::db::db_test_context::DBTestContext;
        use crate::tui::render_test_util::RenderTestUtil;

        fn assert_render(tui: &mut TerminalUserInterface, hint_text: &str, expected_ui: Vec<&str>) {
            let screen_width = 120;
            let area = Rect::new(0, 0, screen_width, 10);
            let mut buf = Buffer::empty(area);

            tui.render(area, &mut buf);

            // The number of spaced between hint text and version tag is dynamic, so we calculate it using the screen width
            let version_text = format!("v {}", env!("CARGO_PKG_VERSION"));
            let padding = screen_width.saturating_sub(u16::try_from(hint_text.len()).unwrap());

            let expected_last_line = format!(
                "{hint_text}{version_text:>width$}",
                width = padding as usize
            );

            let mut expected = expected_ui;
            expected.push(expected_last_line.as_str());

            RenderTestUtil::assert_eq(expected, &buf);
        }

        #[test]
        #[serial_test::serial]
        fn keyboard_hint_text_for_session_table() {
            let context = DBTestContext::new().unwrap();
            let mut tui = TerminalUserInterface::new(
                context.connection(),
                Box::new(MockClipboard::default()),
            )
            .unwrap();
            let hint_text = " Use a to track a new project. Use ? to show keybinds";

            let expected = vec![
                "┏ [1] Projects ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓┏ [2] Today ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓",
                "┃                                                          ┃┃                                                          ┃",
                "┃                                                          ┃┃                                                          ┃",
                "┃                                                          ┃┃                                                          ┃",
                "┃                                                          ┃┃                                                          ┃",
                "┃                                                          ┃┃                                                          ┃",
                "┃                                                          ┃┃                                                          ┃",
                "┃                                                          ┃┃Total                                             00:00:00┃",
                "┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛",
            ];

            assert_render(&mut tui, hint_text, expected);
        }

        #[test]
        #[serial_test::serial]
        fn keyboard_hint_text_for_project_table() {
            let context = DBTestContext::new().unwrap();
            let mut tui = TerminalUserInterface::new(
                context.connection(),
                Box::new(MockClipboard::default()),
            )
            .unwrap();
            let hint_text = " Use a to add a new project. Use ? to show keybinds";

            // Select the project table
            tui.handle_key_event(key(KeyCode::Char('1')));

            let expected = vec![
                "┏ [1] Projects ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓┏ [2] Today ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓",
                "┃                                                          ┃┃                                                          ┃",
                "┃                                                          ┃┃                                                          ┃",
                "┃                                                          ┃┃                                                          ┃",
                "┃                                                          ┃┃                                                          ┃",
                "┃                                                          ┃┃                                                          ┃",
                "┃                                                          ┃┃                                                          ┃",
                "┃                                                          ┃┃Total                                             00:00:00┃",
                "┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛",
            ];

            assert_render(&mut tui, hint_text, expected);
        }

        #[test]
        #[serial_test::serial]
        fn with_data() {
            let context = initialize_context();
            let mut tui = TerminalUserInterface::new(
                context.connection(),
                Box::new(MockClipboard::default()),
            )
            .unwrap();
            let hint_text = " Use a to track a new project. Use ? to show keybinds";

            let expected = vec![
                "┏ [1] Projects ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓┏ [2] Today ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓",
                "┃Another project With a description                        ┃┃Another project With a description                00:15:00┃",
                "┃One more        With some other text                      ┃┃Project A                                         01:30:30┃",
                "┃Project A                                                 ┃┃                                                          ┃",
                "┃                                                          ┃┃                                                          ┃",
                "┃                                                          ┃┃                                                          ┃",
                "┃                                                          ┃┃                                                          ┃",
                "┃                                                          ┃┃Total                                             01:45:30┃",
                "┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛",
            ];

            assert_render(&mut tui, hint_text, expected);
        }

        #[test]
        #[serial_test::serial]
        fn copy_keybind_overlay() {
            let context = initialize_context();
            let mut tui = TerminalUserInterface::new(
                context.connection(),
                Box::new(MockClipboard::default()),
            )
            .unwrap();

            tui.handle_key_event(key(KeyCode::Char('c')));

            let area = Rect::new(0, 0, 120, 10);
            let mut buf = Buffer::empty(area);

            tui.render(area, &mut buf);

            let expected = vec![
                "┏ [1] Projects ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓┏ [2] Today ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓",
                "┃Another project With a description                        ┃┃Another project With a description                00:15:00┃",
                "┃One more        With some other text                      ┃┃Project A                                         01:30:30┃",
                "┃Project A                                                 ┃┃                                                          ┃",
                "┃                                                          ┃┃                                                          ┃",
                "┃                                                          ┃┃                                                          ┃",
                "┃                                                          ┃┃                                                          ┃",
                "                                                                                                                        ",
                "                      c copy all info, n copy name, d copy description t copy time p copy project                       ",
                "                                                                                                                        ",
            ];

            RenderTestUtil::assert_eq(expected, &buf);
        }
    }
}
