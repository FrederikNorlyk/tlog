use crate::tui::components::dialog::Dialog;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, Widget, Wrap};

pub struct ErrorDialog {
    message: String,
    scroll: u16,
    max_scroll: u16,
}

impl ErrorDialog {
    #[must_use]
    pub fn new(message: String) -> Self {
        Self {
            message,
            scroll: 0,
            max_scroll: 0,
        }
    }

    pub fn handle_key_event(&mut self, key_event: KeyEvent) -> ErrorDialogEvent {
        let ctrl_key_is_held = key_event.modifiers.contains(KeyModifiers::CONTROL);

        match key_event.code {
            KeyCode::Enter | KeyCode::Esc => ErrorDialogEvent::Dismissed,
            KeyCode::Up | KeyCode::Char('k') => {
                self.scroll = self.scroll.saturating_sub(1);
                ErrorDialogEvent::Consumed
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.scroll = self.scroll.saturating_add(1).min(self.max_scroll);
                ErrorDialogEvent::Consumed
            }
            KeyCode::PageUp => {
                self.scroll = self.scroll.saturating_sub(8);
                ErrorDialogEvent::Consumed
            }
            KeyCode::PageDown => {
                self.scroll = self.scroll.saturating_add(8).min(self.max_scroll);
                ErrorDialogEvent::Consumed
            }
            KeyCode::Char('u') if ctrl_key_is_held => {
                self.scroll = self.scroll.saturating_sub(8);
                ErrorDialogEvent::Consumed
            }
            KeyCode::Char('d') if ctrl_key_is_held => {
                self.scroll = self.scroll.saturating_add(8).min(self.max_scroll);
                ErrorDialogEvent::Consumed
            }
            _ => ErrorDialogEvent::Consumed,
        }
    }

    pub fn render(&mut self, area: Rect, buf: &mut Buffer) {
        let instructions = Line::from(vec!["↑/↓".blue().bold(), " scroll, ".into()]).centered();

        let dialog = Dialog::constrained(Constraint::Percentage(90), Constraint::Percentage(80))
            .title_bottom(instructions);

        let inner = dialog.render(area, buf);

        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Fill(1)])
            .split(inner);

        Paragraph::new("Error")
            .yellow()
            .bold()
            .render(chunks[0], buf);

        let paragraph = Paragraph::new(self.message.as_str()).wrap(Wrap { trim: false });

        self.max_scroll = paragraph
            .line_count(chunks[1].width)
            .saturating_sub(chunks[1].height as usize)
            .try_into()
            .unwrap_or(u16::MAX);
        self.scroll = self.scroll.min(self.max_scroll);

        paragraph.scroll((self.scroll, 0)).render(chunks[1], buf);
    }
}

#[derive(Debug, Eq, PartialEq, Copy, Clone)]
pub enum ErrorDialogEvent {
    Dismissed,
    Consumed,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::render_test_util::RenderTestUtil;
    use crossterm::event::KeyModifiers;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn render_text(dialog: &mut ErrorDialog) -> String {
        let area = Rect::new(0, 0, 60, 14);
        let mut buffer = Buffer::empty(area);
        dialog.render(area, &mut buffer);
        RenderTestUtil::flatten(&buffer)
    }

    #[test]
    fn wraps_and_scrolls_long_error_output() {
        let message = (0..24)
            .map(|line| format!("diagnostic {line:02}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut dialog = ErrorDialog::new(message);

        let first_page = render_text(&mut dialog);
        assert!(first_page.contains("diagnostic 00"));
        assert!(!first_page.contains("diagnostic 23"));

        for _ in 0..2 {
            assert_eq!(
                dialog.handle_key_event(key(KeyCode::PageDown)),
                ErrorDialogEvent::Consumed
            );
        }

        let last_page = render_text(&mut dialog);
        assert!(last_page.contains("diagnostic 23"));
        assert!(!last_page.contains("diagnostic 00"));
    }

    #[test]
    fn wraps_long_output_lines() {
        let message = format!("{}WRAPPED-END", "x".repeat(60));
        let mut dialog = ErrorDialog::new(message);

        assert!(render_text(&mut dialog).contains("WRAPPED-END"));
    }

    #[test]
    fn scrolling_stops_at_the_end_of_the_error_output() {
        let message = (0..24)
            .map(|line| format!("diagnostic {line:02}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut dialog = ErrorDialog::new(message);

        render_text(&mut dialog);
        for _ in 0..100 {
            dialog.handle_key_event(key(KeyCode::PageDown));
        }

        assert_eq!(dialog.scroll, dialog.max_scroll);
        let last_page = render_text(&mut dialog);
        assert!(last_page.contains("diagnostic 23"));

        dialog.handle_key_event(key(KeyCode::Down));
        assert_eq!(dialog.scroll, dialog.max_scroll);
    }

    #[test]
    fn arrow_and_unhandled_keys_are_consumed() {
        let mut dialog = ErrorDialog::new("Details".to_string());

        for code in [
            KeyCode::Up,
            KeyCode::Char('k'),
            KeyCode::Down,
            KeyCode::Char('j'),
            KeyCode::PageUp,
            KeyCode::Char('q'),
        ] {
            assert_eq!(
                dialog.handle_key_event(key(code)),
                ErrorDialogEvent::Consumed
            );
        }
    }

    #[test]
    fn enter_and_escape_dismiss_the_error() {
        let mut dialog = ErrorDialog::new("Details".to_string());

        assert_eq!(
            dialog.handle_key_event(key(KeyCode::Enter)),
            ErrorDialogEvent::Dismissed
        );
        assert_eq!(
            dialog.handle_key_event(key(KeyCode::Esc)),
            ErrorDialogEvent::Dismissed
        );
    }
}
