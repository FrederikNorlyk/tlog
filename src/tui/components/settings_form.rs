use crate::core::config::ConfigMetadata;
use crate::core::issue_tracker::IssueTracker;
use crate::core::time_format::TimeFormat;
use crate::model::opener::Opener;
use crate::tui::components::dialog::Dialog;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Widget, Wrap};
use ratatui_textarea::TextArea;

const TIME_FORMATS: [TimeFormat; 4] = [
    TimeFormat::HoursMinutesSeconds,
    TimeFormat::HoursMinutes,
    TimeFormat::DecimalHours,
    TimeFormat::Seconds,
];

const TIME_FORMAT_GUIDANCE: &str = "Controls how tracked durations are displayed.";
const ISSUE_TRACKER_GUIDANCE: &str =
    "Jira looks up issue details when creating projects; None disables issue lookup.";
const ISSUE_ID_PREFIX_GUIDANCE: &str = "Optional text added before issue IDs, e.g. PROJ-.";
const OPENER_GUIDANCE: &str = "Optional destination used to open projects.";
const OPENER_URL_GUIDANCE: &str = "Address opened for a project; %s is replaced with the project name. Example: https://jira.example/browse/%s";
const OPENER_NAME_GUIDANCE: &str = "Label shown in the TUI open action, e.g. Jira.";

#[derive(Clone, Copy, Eq, PartialEq)]
enum SettingsField {
    TimeFormat,
    IssueTracker,
    IssueIdPrefix,
    OpenerEnabled,
    OpenerUrl,
    OpenerName,
}

pub struct SettingsForm<'a> {
    time_format: TimeFormat,
    issue_tracker_is_jira: bool,
    issue_id_prefix: TextArea<'a>,
    opener_enabled: bool,
    opener_url: TextArea<'a>,
    opener_name: TextArea<'a>,
    focused_field: SettingsField,
    validation_message: Option<String>,
}

impl SettingsForm<'static> {
    #[must_use]
    pub fn new(config: &ConfigMetadata) -> Self {
        let (issue_tracker_is_jira, id_prefix) = match config.issue_tracker() {
            Some(IssueTracker::Jira { id_prefix }) => (true, id_prefix.clone().unwrap_or_default()),
            None => (false, String::new()),
        };
        let (opener_enabled, url, name) = config.opener().as_ref().map_or_else(
            || (false, String::new(), String::new()),
            |opener| {
                (
                    true,
                    opener.url_template().to_string(),
                    opener.name().to_string(),
                )
            },
        );

        let mut issue_id_prefix = Self::text_area("Issue ID prefix", id_prefix);
        issue_id_prefix.set_placeholder_text("PROJ-");
        let mut opener_url = Self::text_area("Opener URL", url);
        opener_url.set_placeholder_text("https://jira.example/browse/%s");
        let mut opener_name = Self::text_area("Opener name", name);
        opener_name.set_placeholder_text("Jira");

        Self {
            time_format: config.time_format(),
            issue_tracker_is_jira,
            issue_id_prefix,
            opener_enabled,
            opener_url,
            opener_name,
            focused_field: SettingsField::TimeFormat,
            validation_message: None,
        }
    }

    fn text_area(title: &'static str, value: String) -> TextArea<'static> {
        let mut text_area = TextArea::new(vec![value]);
        text_area.set_style(Style::default().fg(Color::DarkGray));
        text_area.set_cursor_style(Style::default());
        text_area.set_block(
            Block::default()
                .border_style(Color::DarkGray)
                .borders(Borders::ALL)
                .title(title),
        );
        text_area
    }

    pub fn handle_key_event(&mut self, key_event: KeyEvent) -> SettingsFormEvent {
        let ctrl_key_is_held = key_event.modifiers.contains(KeyModifiers::CONTROL);
        if key_event.code == KeyCode::Enter
            || (ctrl_key_is_held && key_event.code == KeyCode::Char('s'))
        {
            return self.save();
        }

        match key_event.code {
            KeyCode::Tab => self.move_focus(true),
            KeyCode::BackTab => self.move_focus(false),
            KeyCode::Left => self.change_choice(-1),
            KeyCode::Right => self.change_choice(1),
            _ => {
                if let Some(text_area) = self.focused_text_area_mut() {
                    text_area.input(key_event);
                }
            }
        }

        SettingsFormEvent::Consumed
    }

    fn save(&mut self) -> SettingsFormEvent {
        let url = Self::field_value(&self.opener_url);
        let name = Self::field_value(&self.opener_name);
        if self.opener_enabled && (url.is_empty() || name.is_empty()) {
            self.validation_message = Some("Opener URL and name are required.".to_string());
            return SettingsFormEvent::Consumed;
        }

        self.validation_message = None;
        let issue_tracker = self.issue_tracker_is_jira.then(|| IssueTracker::Jira {
            id_prefix: nonempty(Self::field_value(&self.issue_id_prefix)),
        });
        let opener = self.opener_enabled.then(|| Opener::new(url, name));
        SettingsFormEvent::Save(ConfigMetadata::new(self.time_format, opener, issue_tracker))
    }

    fn field_value(text_area: &TextArea<'_>) -> String {
        text_area
            .lines()
            .first()
            .map_or("", String::as_str)
            .trim()
            .to_string()
    }

    fn move_focus(&mut self, forward: bool) {
        let fields = self.focusable_fields();
        let current = fields
            .iter()
            .position(|field| *field == self.focused_field)
            .unwrap_or_default();
        let next = if forward {
            (current + 1) % fields.len()
        } else {
            (current + fields.len() - 1) % fields.len()
        };
        self.focused_field = fields[next];
        self.validation_message = None;
    }

    fn focusable_fields(&self) -> Vec<SettingsField> {
        let mut fields = vec![SettingsField::TimeFormat, SettingsField::IssueTracker];
        if self.issue_tracker_is_jira {
            fields.push(SettingsField::IssueIdPrefix);
        }
        fields.push(SettingsField::OpenerEnabled);
        if self.opener_enabled {
            fields.extend([SettingsField::OpenerUrl, SettingsField::OpenerName]);
        }
        fields
    }

    fn change_choice(&mut self, direction: i8) {
        match self.focused_field {
            SettingsField::TimeFormat => {
                let index = TIME_FORMATS
                    .iter()
                    .position(|format| *format == self.time_format)
                    .unwrap_or_default();
                let next = if direction > 0 {
                    (index + 1) % TIME_FORMATS.len()
                } else {
                    (index + TIME_FORMATS.len() - 1) % TIME_FORMATS.len()
                };
                self.time_format = TIME_FORMATS[next];
            }
            SettingsField::IssueTracker => {
                self.issue_tracker_is_jira = direction > 0;
                self.adjust_focus_after_toggle();
            }
            SettingsField::OpenerEnabled => {
                self.opener_enabled = direction > 0;
                self.adjust_focus_after_toggle();
            }
            _ => {
                if let Some(text_area) = self.focused_text_area_mut() {
                    text_area.input(KeyEvent::new(
                        if direction < 0 {
                            KeyCode::Left
                        } else {
                            KeyCode::Right
                        },
                        KeyModifiers::NONE,
                    ));
                }
            }
        }
        self.validation_message = None;
    }

    fn adjust_focus_after_toggle(&mut self) {
        if !self.focusable_fields().contains(&self.focused_field) {
            self.focused_field = SettingsField::IssueTracker;
        }
    }

    fn focused_text_area_mut(&mut self) -> Option<&mut TextArea<'static>> {
        match self.focused_field {
            SettingsField::IssueIdPrefix if self.issue_tracker_is_jira => {
                Some(&mut self.issue_id_prefix)
            }
            SettingsField::OpenerUrl if self.opener_enabled => Some(&mut self.opener_url),
            SettingsField::OpenerName if self.opener_enabled => Some(&mut self.opener_name),
            _ => None,
        }
    }

    fn render_selector(title: &'static str, value: &str, focused: bool) -> Paragraph<'static> {
        let title_style = Style::default().fg(if focused {
            Color::Yellow
        } else {
            Color::DarkGray
        });
        let value_style = Style::default()
            .fg(if focused { Color::Yellow } else { Color::Gray })
            .add_modifier(if focused {
                Modifier::BOLD
            } else {
                Modifier::empty()
            });
        Paragraph::new(Line::from(vec![
            Span::styled(format!("{title}:"), title_style),
            Span::raw(" "),
            Span::styled(format!("‹ {value} ›"), value_style),
        ]))
    }

    fn update_text_area_blocks(&mut self) {
        Self::set_text_area_block(
            &mut self.issue_id_prefix,
            "Issue ID prefix",
            self.focused_field == SettingsField::IssueIdPrefix,
            self.issue_tracker_is_jira,
        );
        Self::set_text_area_block(
            &mut self.opener_url,
            "Opener URL",
            self.focused_field == SettingsField::OpenerUrl,
            self.opener_enabled,
        );
        Self::set_text_area_block(
            &mut self.opener_name,
            "Opener name",
            self.focused_field == SettingsField::OpenerName,
            self.opener_enabled,
        );
    }

    fn set_text_area_block(
        text_area: &mut TextArea<'static>,
        title: &'static str,
        focused: bool,
        enabled: bool,
    ) {
        let color = if !enabled {
            Color::DarkGray
        } else if focused {
            Color::Yellow
        } else {
            Color::Gray
        };
        text_area.set_block(
            Block::default()
                .border_style(color)
                .borders(Borders::ALL)
                .title(title),
        );
        if focused {
            text_area.set_cursor_style(Style::default().add_modifier(Modifier::REVERSED));
        } else {
            text_area.set_cursor_style(Style::default());
        }
    }
}

impl Widget for &mut SettingsForm<'static> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        self.update_text_area_blocks();
        let instructions = self
            .validation_message
            .as_deref()
            .unwrap_or("Tab moves, ←/→ changes choices, Ctrl+S or Enter saves.");
        let instruction_line = Line::from(instructions.to_string()).yellow();
        let dialog = Dialog::constrained(Constraint::Percentage(95), Constraint::Percentage(95))
            .without_cancel_hint()
            .title_bottom(instruction_line);
        let inner = dialog.render(area, buf);
        let (content, content_height, focused_y) = build_content(self, inner.width.max(1));
        let scroll = scroll_to_field(focused_y, content_height, inner.height);
        for visible_y in 0..inner.height.min(content_height.saturating_sub(scroll)) {
            for x in 0..inner.width {
                buf[(inner.x + x, inner.y + visible_y)] = content[(x, scroll + visible_y)].clone();
            }
        }
    }
}

fn build_content(form: &mut SettingsForm<'static>, width: u16) -> (Buffer, u16, u16) {
    let guidance_heights = [
        guidance_height(TIME_FORMAT_GUIDANCE, width),
        guidance_height(ISSUE_TRACKER_GUIDANCE, width),
        guidance_height(ISSUE_ID_PREFIX_GUIDANCE, width),
        guidance_height(OPENER_GUIDANCE, width),
        guidance_height(OPENER_URL_GUIDANCE, width),
        guidance_height(OPENER_NAME_GUIDANCE, width),
    ];
    let content_height = 12 + guidance_heights.iter().copied().sum::<u16>();
    let focused_field = form.focused_field;
    let time_format_value = format!("{:?}", form.time_format);
    let mut content = SettingsContent::new(width, content_height, focused_field);

    content.render_choice(
        SettingsField::TimeFormat,
        "Time format",
        &time_format_value,
        TIME_FORMAT_GUIDANCE,
        guidance_heights[0],
    );
    content.render_choice(
        SettingsField::IssueTracker,
        "Issue tracker",
        if form.issue_tracker_is_jira {
            "Jira"
        } else {
            "None"
        },
        ISSUE_TRACKER_GUIDANCE,
        guidance_heights[1],
    );
    content.render_text(
        SettingsField::IssueIdPrefix,
        &mut form.issue_id_prefix,
        ISSUE_ID_PREFIX_GUIDANCE,
        guidance_heights[2],
    );
    content.render_choice(
        SettingsField::OpenerEnabled,
        "Opener",
        if form.opener_enabled { "Yes" } else { "No" },
        OPENER_GUIDANCE,
        guidance_heights[3],
    );
    content.render_text(
        SettingsField::OpenerUrl,
        &mut form.opener_url,
        OPENER_URL_GUIDANCE,
        guidance_heights[4],
    );
    content.render_text(
        SettingsField::OpenerName,
        &mut form.opener_name,
        OPENER_NAME_GUIDANCE,
        guidance_heights[5],
    );
    (content.buffer, content_height, content.focused_y)
}

struct SettingsContent {
    buffer: Buffer,
    width: u16,
    y: u16,
    focused_y: u16,
    focused_field: SettingsField,
}

impl SettingsContent {
    fn new(width: u16, height: u16, focused_field: SettingsField) -> Self {
        Self {
            buffer: Buffer::empty(Rect::new(0, 0, width, height)),
            width,
            y: 0,
            focused_y: 0,
            focused_field,
        }
    }

    fn render_choice(
        &mut self,
        field: SettingsField,
        title: &'static str,
        value: &str,
        guidance: &'static str,
        guidance_height: u16,
    ) {
        self.mark_focus(field);
        SettingsForm::render_selector(title, value, self.focused_field == field)
            .render(row(self.width, self.y, 1), &mut self.buffer);
        self.y += 1;
        render_guidance(
            guidance,
            row(self.width, self.y, guidance_height),
            &mut self.buffer,
        );
        self.y += guidance_height;
    }

    fn render_text(
        &mut self,
        field: SettingsField,
        text_area: &mut TextArea<'static>,
        guidance: &'static str,
        guidance_height: u16,
    ) {
        self.mark_focus(field);
        text_area.render(row(self.width, self.y, 3), &mut self.buffer);
        self.y += 3;
        render_guidance(
            guidance,
            row(self.width, self.y, guidance_height),
            &mut self.buffer,
        );
        self.y += guidance_height;
    }

    fn mark_focus(&mut self, field: SettingsField) {
        if self.focused_field == field {
            self.focused_y = self.y;
        }
    }
}

fn row(width: u16, y: u16, height: u16) -> Rect {
    Rect::new(0, y, width, height)
}

fn guidance_height(text: &'static str, width: u16) -> u16 {
    u16::try_from(
        Paragraph::new(text)
            .wrap(Wrap { trim: true })
            .line_count(width)
            .max(1),
    )
    .unwrap_or(u16::MAX)
}

fn render_guidance(text: &'static str, area: Rect, buf: &mut Buffer) {
    Paragraph::new(text)
        .wrap(Wrap { trim: true })
        .render(area, buf);
}

fn scroll_to_field(focused_y: u16, content_height: u16, viewport_height: u16) -> u16 {
    let max_scroll = content_height.saturating_sub(viewport_height);
    focused_y
        .saturating_sub(viewport_height / 2)
        .min(max_scroll)
}

pub enum SettingsFormEvent {
    Save(ConfigMetadata),
    Consumed,
}

fn nonempty(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::render_test_util::RenderTestUtil;
    use crossterm::event::KeyModifiers;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn type_text(form: &mut SettingsForm<'static>, text: &str) {
        for character in text.chars() {
            form.handle_key_event(key(KeyCode::Char(character)));
        }
    }

    #[test]
    fn shows_default_settings_and_guidance_for_each_setting() {
        let mut form = SettingsForm::new(&ConfigMetadata::default());
        let area = Rect::new(0, 0, 80, 24);
        let mut buffer = Buffer::empty(area);

        form.render(area, &mut buffer);

        let text = RenderTestUtil::flatten(&buffer);
        for expected in [
            "HoursMinutesSeconds",
            "None",
            "Controls how tracked durations are displayed",
            "Jira looks up issue details",
            "None disables issue",
            "lookup.",
            "Optional text added before issue IDs",
            "PROJ-",
            "Address opened for a project; %s is replaced",
            "https://jira.example",
            "browse/%s",
            "Label shown in the TUI open action",
        ] {
            assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
        }
    }

    #[test]
    fn short_terminal_scrolls_to_the_focused_setting() {
        let config = ConfigMetadata::new(
            TimeFormat::HoursMinutesSeconds,
            Some(Opener::new("https://jira.example/browse/%s", "Jira")),
            Some(IssueTracker::Jira {
                id_prefix: Some("PROJ-".to_string()),
            }),
        );
        let mut form = SettingsForm::new(&config);
        for _ in 0..5 {
            form.handle_key_event(key(KeyCode::Tab));
        }
        let area = Rect::new(0, 0, 80, 16);
        let mut buffer = Buffer::empty(area);

        form.render(area, &mut buffer);

        let text = RenderTestUtil::flatten(&buffer);
        assert!(
            text.contains("Opener name"),
            "missing focused field in:\n{text}"
        );
        assert!(text.contains("Label shown in the TUI open action"));
    }

    #[test]
    fn shows_existing_values_for_all_settings() {
        let config = ConfigMetadata::new(
            TimeFormat::DecimalHours,
            Some(Opener::new("https://jira.example/browse/%s", "My Jira")),
            Some(IssueTracker::Jira {
                id_prefix: Some("TEAM-".to_string()),
            }),
        );
        let mut form = SettingsForm::new(&config);
        let area = Rect::new(0, 0, 140, 32);
        let mut buffer = Buffer::empty(area);

        form.render(area, &mut buffer);

        let text = RenderTestUtil::flatten(&buffer);
        for expected in [
            "DecimalHours",
            "Jira",
            "TEAM-",
            "https://jira.example/browse/%s",
            "My Jira",
        ] {
            assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
        }
    }

    #[test]
    fn blank_issue_prefix_is_saved_as_unset() {
        let mut form = SettingsForm::new(&ConfigMetadata::default());
        form.handle_key_event(key(KeyCode::Tab));
        form.handle_key_event(key(KeyCode::Right));

        let event = form.handle_key_event(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));

        match event {
            SettingsFormEvent::Save(config) => assert!(matches!(
                config.issue_tracker(),
                Some(IssueTracker::Jira { id_prefix: None })
            )),
            SettingsFormEvent::Consumed => panic!("expected settings to save"),
        }
    }

    #[test]
    fn keyboard_edits_and_saves_supported_settings() {
        let mut form = SettingsForm::new(&ConfigMetadata::default());

        form.handle_key_event(key(KeyCode::Right));
        form.handle_key_event(key(KeyCode::Tab));
        form.handle_key_event(key(KeyCode::Right));
        form.handle_key_event(key(KeyCode::Tab));
        type_text(&mut form, "PROJ-");
        form.handle_key_event(key(KeyCode::Tab));
        form.handle_key_event(key(KeyCode::Right));
        form.handle_key_event(key(KeyCode::Tab));
        type_text(&mut form, "https://jira.example/browse/%s");
        form.handle_key_event(key(KeyCode::Tab));
        type_text(&mut form, "Jira");

        let event = form.handle_key_event(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));

        match event {
            SettingsFormEvent::Save(config) => {
                assert_eq!(config.time_format(), TimeFormat::HoursMinutes);
                assert!(matches!(
                    config.issue_tracker(),
                    Some(IssueTracker::Jira { id_prefix }) if id_prefix.as_deref() == Some("PROJ-")
                ));
                let opener = config.opener().as_ref().unwrap();
                assert_eq!(opener.url_template(), "https://jira.example/browse/%s");
                assert_eq!(opener.name(), "Jira");
            }
            SettingsFormEvent::Consumed => panic!("expected settings to save"),
        }
    }

    #[test]
    fn opener_fields_are_required_when_opener_is_enabled() {
        let mut form = SettingsForm::new(&ConfigMetadata::default());
        form.handle_key_event(key(KeyCode::Tab));
        form.handle_key_event(key(KeyCode::Tab));
        form.handle_key_event(key(KeyCode::Right));

        let event = form.handle_key_event(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));

        assert!(matches!(event, SettingsFormEvent::Consumed));
        let area = Rect::new(0, 0, 140, 32);
        let mut buffer = Buffer::empty(area);
        form.render(area, &mut buffer);
        assert!(RenderTestUtil::flatten(&buffer).contains("Opener URL and name are required"));
    }
}
