use crate::core::issue_tracker::issue::Issue;
use crate::core::issue_tracker::issue_provider::IssueProvider;
use crate::model::project::Project;
use crate::tui::components::dialog::Dialog;
use anyhow::Context;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::prelude::{Color, Widget};
use ratatui::style::Style;
use ratatui::widgets::{Block, Borders, Paragraph};
use ratatui_textarea::TextArea;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

pub struct IssueFinderForm<'a> {
    id_text_area: TextArea<'a>,
    error_text: Option<String>,
    issue_provider: Arc<dyn IssueProvider>,
    lookup_result: Option<Receiver<anyhow::Result<Option<Issue>>>>,
    loading_frame: u8,
}

impl IssueFinderForm<'_> {
    #[must_use]
    pub fn new(issue_provider: Arc<dyn IssueProvider>) -> Self {
        let mut id_text_area = TextArea::new(vec![]);

        id_text_area.set_style(Style::default().fg(Color::DarkGray));

        id_text_area.set_block(
            Block::default()
                .border_style(Color::DarkGray)
                .borders(Borders::ALL)
                .title("Issue ID"),
        );

        Self {
            id_text_area,
            error_text: None,
            issue_provider,
            lookup_result: None,
            loading_frame: 1,
        }
    }

    /// Handle any key event from the user.
    ///
    /// Lookup results, including errors, are returned by [`Self::tick`].
    pub fn handle_key_event(&mut self, key_event: KeyEvent) -> IssueFinderEvent {
        if self.lookup_result.is_some() {
            return IssueFinderEvent::Consumed;
        }

        match key_event.code {
            KeyCode::Esc => return IssueFinderEvent::Cancel,
            KeyCode::Enter => {
                let is_valid = self.validate_form();

                if !is_valid {
                    return IssueFinderEvent::Consumed;
                }

                self.error_text = None;
                self.start_lookup();
                return IssueFinderEvent::Consumed;
            }
            _ => {
                self.id_text_area.input(key_event);
            }
        }

        IssueFinderEvent::Consumed
    }

    /// Poll the issue lookup and advance its loading animation.
    pub fn tick(&mut self) -> Option<IssueFinderEvent> {
        let receiver = self.lookup_result.as_ref()?;

        match receiver.try_recv() {
            Ok(result) => {
                self.lookup_result = None;
                self.loading_frame = 1;

                match result {
                    Ok(Some(issue)) => Some(IssueFinderEvent::ProjectFound {
                        project: issue.into(),
                    }),
                    Ok(None) => {
                        self.error_text = Some("Could not find the issue".to_string());
                        Some(IssueFinderEvent::Consumed)
                    }
                    Err(error) => Some(IssueFinderEvent::Failed { error }),
                }
            }
            Err(TryRecvError::Empty) => {
                self.loading_frame = self.loading_frame % 3 + 1;
                None
            }
            Err(TryRecvError::Disconnected) => {
                self.lookup_result = None;
                self.loading_frame = 1;
                Some(IssueFinderEvent::Failed {
                    error: anyhow::anyhow!("Issue lookup task ended without a result"),
                })
            }
        }
    }

    fn start_lookup(&mut self) {
        let issue_id = self.get_field_value();
        let issue_provider = Arc::clone(&self.issue_provider);
        let (sender, receiver) = mpsc::channel();
        self.lookup_result = Some(receiver);
        self.loading_frame = 1;

        thread::spawn(move || {
            let result = issue_provider
                .fetch_issue(issue_id.as_str())
                .with_context(|| format!("Could not look up issue {issue_id}"));
            let _ = sender.send(result);
        });
    }

    #[must_use]
    pub fn is_loading(&self) -> bool {
        self.lookup_result.is_some()
    }

    fn validate_form(&mut self) -> bool {
        let mut is_valid = true;

        let Some(block) = self.id_text_area.block().cloned() else {
            return false;
        };

        if self.get_field_value().is_empty() {
            is_valid = false;
            self.id_text_area.set_block(block.border_style(Color::Red));
        } else {
            self.id_text_area
                .set_block(block.border_style(Color::DarkGray));
        }

        is_valid
    }

    fn get_field_value(&self) -> String {
        self.id_text_area
            .lines()
            .first()
            .map_or("", String::as_str)
            .trim()
            .to_string()
    }
}

impl Widget for &IssueFinderForm<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let dialog = Dialog::constrained(Constraint::Percentage(90), Constraint::Length(10));

        let inner = dialog.render(area, buf);

        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(3), Constraint::Fill(1)])
            .split(inner);

        self.id_text_area.render(chunks[0], buf);

        if self.is_loading() {
            let dots = ".".repeat(usize::from(self.loading_frame));
            Paragraph::new(format!("Looking up issue{dots}")).render(chunks[1], buf);
        } else if let Some(error) = self.error_text.as_ref() {
            Paragraph::new(error.as_str()).render(chunks[1], buf);
        }
    }
}

pub enum IssueFinderEvent {
    ProjectFound { project: Project },
    Failed { error: anyhow::Error },
    Cancel,
    Consumed,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::render_test_util::RenderTestUtil;
    use crossterm::event::KeyModifiers;
    use std::sync::Mutex;
    use std::sync::mpsc::{self, Receiver, Sender};

    struct MockIssueTracker {
        issue: Option<Issue>,
    }

    struct DeferredIssueProvider {
        started: Sender<()>,
        result: Mutex<Receiver<anyhow::Result<Option<Issue>>>>,
    }

    impl IssueProvider for DeferredIssueProvider {
        fn fetch_issue(&self, _id: &str) -> anyhow::Result<Option<Issue>> {
            self.started.send(()).unwrap();
            self.result.lock().unwrap().recv().unwrap()
        }
    }

    impl IssueProvider for MockIssueTracker {
        fn fetch_issue(&self, _id: &str) -> anyhow::Result<Option<Issue>> {
            Ok(self.issue.clone())
        }
    }

    fn create_form(issue: Option<Issue>) -> IssueFinderForm<'static> {
        IssueFinderForm::new(Arc::new(MockIssueTracker { issue }))
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn render_text(form: &IssueFinderForm<'_>) -> String {
        let area = Rect::new(0, 0, 60, 10);
        let mut buf = Buffer::empty(area);
        form.render(area, &mut buf);
        RenderTestUtil::flatten(&buf)
    }

    fn wait_for_lookup(form: &mut IssueFinderForm<'_>) -> IssueFinderEvent {
        for _ in 0..1_000 {
            if let Some(event) = form.tick() {
                return event;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("issue lookup did not finish");
    }

    #[test]
    fn validate_form() {
        let mut form = create_form(None);

        assert!(!form.validate_form());

        form.id_text_area.insert_str("TEST-123");

        assert!(form.validate_form());
    }

    #[test]
    fn get_field_value() {
        let mut form = create_form(None);

        form.id_text_area.insert_str("  TEST-123  ");

        assert_eq!(form.get_field_value(), "TEST-123");
    }

    mod handle_key_event {
        use super::*;

        #[test]
        fn escape_closes() {
            let mut form = create_form(None);
            let event = form.handle_key_event(key(KeyCode::Esc));

            assert!(matches!(event, IssueFinderEvent::Cancel));
        }

        #[test]
        fn type_into_text_area() {
            let mut form = create_form(None);
            let event = form.handle_key_event(key(KeyCode::Char('A')));

            assert!(matches!(event, IssueFinderEvent::Consumed));
            assert_eq!(form.get_field_value(), "A");
        }

        #[test]
        fn lookup_shows_animated_dots_and_ignores_input_until_it_finishes() {
            let (started_sender, started_receiver) = mpsc::channel();
            let (result_sender, result_receiver) = mpsc::channel();
            let provider = DeferredIssueProvider {
                started: started_sender,
                result: Mutex::new(result_receiver),
            };
            let mut form = IssueFinderForm::new(Arc::new(provider));
            for character in "TEST-123".chars() {
                form.handle_key_event(key(KeyCode::Char(character)));
            }

            assert!(matches!(
                form.handle_key_event(key(KeyCode::Enter)),
                IssueFinderEvent::Consumed
            ));
            started_receiver
                .recv_timeout(std::time::Duration::from_secs(1))
                .unwrap();

            let first_frame = render_text(&form);
            assert!(first_frame.contains("Looking up issue."));

            assert!(matches!(
                form.handle_key_event(key(KeyCode::Esc)),
                IssueFinderEvent::Consumed
            ));
            form.handle_key_event(key(KeyCode::Char('X')));
            assert!(render_text(&form).contains("TEST-123"));

            form.tick();
            let second_frame = render_text(&form);
            assert!(second_frame.contains("Looking up issue.."));

            result_sender.send(Ok(None)).unwrap();
            assert!(matches!(
                wait_for_lookup(&mut form),
                IssueFinderEvent::Consumed
            ));
        }

        mod enter_submits {
            use super::*;

            #[test]
            fn empty_text_area_is_invalid() {
                let mut form = create_form(None);
                let event = form.handle_key_event(key(KeyCode::Enter));

                assert!(matches!(event, IssueFinderEvent::Consumed));
                assert!(form.error_text.is_none());
            }

            #[test]
            fn issue_not_found() {
                let mut form = create_form(None);

                for character in "TEST-123".chars() {
                    form.handle_key_event(key(KeyCode::Char(character)));
                }

                let event = form.handle_key_event(key(KeyCode::Enter));

                assert!(matches!(event, IssueFinderEvent::Consumed));
                assert!(matches!(
                    wait_for_lookup(&mut form),
                    IssueFinderEvent::Consumed
                ));

                assert!(render_text(&form).contains("Could not find the issue"));
            }

            #[test]
            fn issue_found() {
                let issue = Issue {
                    id: "TEST-123".to_string(),
                    description: "Fix bug".to_string(),
                };

                let mut form = create_form(Some(issue));

                for character in "TEST-123".chars() {
                    form.handle_key_event(key(KeyCode::Char(character)));
                }

                let event = form.handle_key_event(key(KeyCode::Enter));

                assert!(matches!(event, IssueFinderEvent::Consumed));
                assert!(matches!(
                    wait_for_lookup(&mut form),
                    IssueFinderEvent::ProjectFound { .. }
                ));
            }
        }
    }

    mod render {
        use super::*;

        #[test]
        fn empty() {
            let form = create_form(None);

            let area = Rect::new(0, 0, 60, 10);
            let mut buf = Buffer::empty(area);

            form.render(area, &mut buf);

            let expected = vec![
                "   ┌─────────────────────────────────────────────── Esc ┐   ",
                "   │┌Issue ID──────────────────────────────────────────┐│   ",
                "   ││                                                  ││   ",
                "   │└──────────────────────────────────────────────────┘│   ",
                "   │                                                    │   ",
                "   │                                                    │   ",
                "   │                                                    │   ",
                "   │                                                    │   ",
                "   │                                                    │   ",
                "   └────────────────────────────────────────────────────┘   ",
            ];

            RenderTestUtil::assert_eq(expected, &buf);
        }

        #[test]
        fn with_text() {
            let mut form = create_form(None);

            form.id_text_area.insert_str("PROJ-123");

            let area = Rect::new(0, 0, 60, 10);
            let mut buf = Buffer::empty(area);

            form.render(area, &mut buf);

            let expected = vec![
                "   ┌─────────────────────────────────────────────── Esc ┐   ",
                "   │┌Issue ID──────────────────────────────────────────┐│   ",
                "   ││PROJ-123                                          ││   ",
                "   │└──────────────────────────────────────────────────┘│   ",
                "   │                                                    │   ",
                "   │                                                    │   ",
                "   │                                                    │   ",
                "   │                                                    │   ",
                "   │                                                    │   ",
                "   └────────────────────────────────────────────────────┘   ",
            ];

            RenderTestUtil::assert_eq(expected, &buf);
        }

        #[test]
        fn error_message() {
            let mut form = create_form(None);

            form.error_text = Some("Could not find the issue".to_string());

            let area = Rect::new(0, 0, 60, 10);
            let mut buf = Buffer::empty(area);

            form.render(area, &mut buf);

            let expected = vec![
                "   ┌─────────────────────────────────────────────── Esc ┐   ",
                "   │┌Issue ID──────────────────────────────────────────┐│   ",
                "   ││                                                  ││   ",
                "   │└──────────────────────────────────────────────────┘│   ",
                "   │Could not find the issue                            │   ",
                "   │                                                    │   ",
                "   │                                                    │   ",
                "   │                                                    │   ",
                "   │                                                    │   ",
                "   └────────────────────────────────────────────────────┘   ",
            ];

            RenderTestUtil::assert_eq(expected, &buf);
        }
    }
}
