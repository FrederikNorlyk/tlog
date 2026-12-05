use crate::tui::components::dialog::Dialog;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, Widget, Wrap};

pub struct ErrorDialog {
    message: String,
    scroll: u16,
}

impl ErrorDialog {
    #[must_use]
    pub fn new(message: String) -> Self {
        Self { message, scroll: 0 }
    }

    pub fn handle_key_event(&mut self, key_event: KeyEvent) -> ErrorDialogEvent {
        match key_event.code {
            KeyCode::Enter | KeyCode::Esc => ErrorDialogEvent::Dismissed,
            KeyCode::Up | KeyCode::Char('k') => {
                self.scroll = self.scroll.saturating_sub(1);
                ErrorDialogEvent::Consumed
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.scroll = self.scroll.saturating_add(1);
                ErrorDialogEvent::Consumed
            }
            KeyCode::PageUp => {
                self.scroll = self.scroll.saturating_sub(8);
                ErrorDialogEvent::Consumed
            }
            KeyCode::PageDown => {
                self.scroll = self.scroll.saturating_add(8);
                ErrorDialogEvent::Consumed
            }
            _ => ErrorDialogEvent::Consumed,
        }
    }

    pub fn render(&self, area: Rect, buf: &mut Buffer) {
        let instructions = Line::from(vec![
            "↑/↓".blue().bold(),
            " scroll, ".into(),
            "Enter/Esc".blue().bold(),
            " dismiss ".into(),
        ])
        .centered();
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
        Paragraph::new(self.message.as_str())
            .wrap(Wrap { trim: false })
            .scroll((self.scroll, 0))
            .render(chunks[1], buf);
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
    use crossterm::event::KeyModifiers;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn render_text(dialog: &ErrorDialog) -> String {
        let area = Rect::new(0, 0, 60, 14);
        let mut buffer = Buffer::empty(area);
        dialog.render(area, &mut buffer);

        buffer
            .content()
            .iter()
            .fold(String::new(), |mut text, cell| {
                text.push_str(cell.symbol());
                text
            })
    }

    #[test]
    fn wraps_and_scrolls_long_error_output() {
        let message = (0..24)
            .map(|line| format!("diagnostic {line:02}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut dialog = ErrorDialog::new(message);

        let first_page = render_text(&dialog);
        assert!(first_page.contains("diagnostic 00"));
        assert!(!first_page.contains("diagnostic 23"));

        for _ in 0..2 {
            assert_eq!(
                dialog.handle_key_event(key(KeyCode::PageDown)),
                ErrorDialogEvent::Consumed
            );
        }

        let last_page = render_text(&dialog);
        assert!(last_page.contains("diagnostic 23"));
        assert!(!last_page.contains("diagnostic 00"));
    }

    #[test]
    fn wraps_long_output_lines() {
        let message = format!("{}WRAPPED-END", "x".repeat(60));
        let dialog = ErrorDialog::new(message);

        assert!(render_text(&dialog).contains("WRAPPED-END"));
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
