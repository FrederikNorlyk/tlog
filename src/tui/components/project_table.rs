use crate::core::config::{Config, ConfigMetadata};
use crate::core::issue_tracker::IssueTracker;
use crate::db::project_repository::ProjectRepository;
use crate::model::ids::ProjectId;
use crate::model::project::Project;
use crate::tui::components::alert_dialog::{AlertDialog, AlertDialogEvent};
use crate::tui::components::issue_finder_form::{IssueFinderEvent, IssueFinderForm};
use crate::tui::components::keybinds_dialog::Keybind;
use crate::tui::components::project_form::{ProjectForm, ProjectFormEvent};
use crate::tui::terminal_user_interface::KeyEventResult;
use anyhow::Context;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::symbols::border;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Cell, Row, StatefulWidget, Table, TableState, Widget};
use rusqlite::Connection;
use std::sync::Arc;

pub struct ProjectTable<'a> {
    projects: Vec<Project>,
    table_state: TableState,
    connection: &'a Connection,
    is_showing_deletion_alert_dialog: bool,
    project_form: Option<ProjectForm<'a>>,
    issue_finder_form: Option<IssueFinderForm<'a>>,
    table_height: u16,
    config: ConfigMetadata,
}

impl<'a> ProjectTable<'a> {
    /// Returns a new Project table.
    ///
    /// # Errors
    /// Returns an error if querying project fails.
    pub fn new(connection: &'a Connection) -> anyhow::Result<Self> {
        Self::new_with_config(connection, Config::get()?)
    }

    /// Returns a new project table using the supplied settings.
    ///
    /// # Errors
    /// Returns an error if querying project fails.
    pub fn new_with_config(
        connection: &'a Connection,
        config: ConfigMetadata,
    ) -> anyhow::Result<Self> {
        let project_repository = ProjectRepository::new(connection);

        let projects = project_repository
            .list()
            .with_context(|| "Could not load projects".to_string())?;

        Ok(Self {
            projects,
            table_state: TableState::default(),
            connection,
            is_showing_deletion_alert_dialog: false,
            project_form: None,
            issue_finder_form: None,
            table_height: 0,
            config,
        })
    }

    pub fn set_config(&mut self, config: ConfigMetadata) {
        self.config = config;
    }

    pub fn render(&mut self, area: Rect, buf: &mut Buffer, is_active: bool) {
        let mut max_name_length: u16 = 5;

        let mut rows: Vec<Row> = Vec::new();

        for project in &self.projects {
            let description = project.description.as_deref().unwrap_or_default();
            let name = project.name.as_str();
            let name_length = u16::try_from(name.len()).unwrap_or(u16::MAX);

            max_name_length = max_name_length.max(name_length);

            rows.push(Row::new(vec![
                Cell::from(name).bold(),
                Cell::from(description),
            ]));
        }

        let widths = [Constraint::Length(max_name_length), Constraint::Fill(1)];

        let title = Line::from(" [1] Projects ");

        let mut table_block = Block::bordered().title(title).border_set(border::THICK);

        if is_active {
            table_block = table_block.green();
        }

        let table = Table::new(rows, widths)
            .block(table_block)
            .row_highlight_style(Style::new().reversed());

        StatefulWidget::render(table, area, buf, &mut self.table_state);

        self.table_height = area.height - 2; // Subtract block borders

        if let Some(form) = &mut self.project_form {
            form.render(area, buf);
        }

        if let Some(form) = &mut self.issue_finder_form {
            form.render(area, buf);
        }

        if self.is_showing_deletion_alert_dialog {
            let dialog = AlertDialog::new("You are about to delete a project");
            dialog.render(area, buf);
        }
    }

    /// Poll the issue lookup while one is running.
    ///
    /// # Errors
    /// Returns an error if creating a project from the returned issue fails.
    pub fn tick(&mut self) -> anyhow::Result<()> {
        let event = self
            .issue_finder_form
            .as_mut()
            .and_then(IssueFinderForm::tick);

        if let Some(event) = event {
            self.handle_issue_finder_event(event)?;
        }

        Ok(())
    }

    #[must_use]
    pub fn is_issue_lookup_pending(&self) -> bool {
        self.issue_finder_form
            .as_ref()
            .is_some_and(IssueFinderForm::is_loading)
    }

    /// Handle user keypresses
    ///
    /// # Errors
    ///
    /// Returns an error if executing user commands fails.
    pub fn handle_key_event(&mut self, key_event: KeyEvent) -> anyhow::Result<KeyEventResult> {
        if self.is_showing_deletion_alert_dialog {
            return self.handle_deletion_alert_dialog_key_event(key_event);
        } else if self.project_form.is_some() {
            return self.handle_project_form_key_event(key_event);
        } else if self.issue_finder_form.is_some() {
            return self.handle_issue_finder_form_key_event(key_event);
        }

        let has_selected_project = self.get_selected_project().is_some();
        let half_page = self.table_height.saturating_sub(1) / 2;
        let ctrl_key_is_held = key_event.modifiers.contains(KeyModifiers::CONTROL);

        if ctrl_key_is_held {
            return match key_event.code {
                KeyCode::Char('u') => {
                    self.table_state.scroll_up_by(half_page);
                    return Ok(KeyEventResult::Consumed);
                }
                KeyCode::Char('d') => {
                    self.table_state.scroll_down_by(half_page);
                    return Ok(KeyEventResult::Consumed);
                }
                _ => Ok(KeyEventResult::Unused),
            };
        }

        if let Some(issue_tracker) = self.config.issue_tracker() {
            match key_event.code {
                KeyCode::Char('a') => {
                    self.issue_finder_form =
                        Some(IssueFinderForm::new(Arc::new(issue_tracker.clone())));
                    return Ok(KeyEventResult::Consumed);
                }
                KeyCode::Char('A') => {
                    self.project_form = Some(ProjectForm::new(None, None, None));
                    return Ok(KeyEventResult::Consumed);
                }
                _ => {}
            }
        }

        match key_event.code {
            KeyCode::Char('a') => self.project_form = Some(ProjectForm::new(None, None, None)),
            KeyCode::Char('j') | KeyCode::Down => self.table_state.select_next(),
            KeyCode::Char('k') | KeyCode::Up => self.table_state.select_previous(),
            KeyCode::Char('o') if has_selected_project => self.open_selected_project()?,
            KeyCode::PageUp => self.table_state.scroll_up_by(self.table_height),
            KeyCode::PageDown => self.table_state.scroll_down_by(self.table_height),
            KeyCode::Char('g') | KeyCode::Home => self.table_state.select_first(),
            KeyCode::Char('G') | KeyCode::End => self.table_state.select_last(),
            KeyCode::Char('e') if has_selected_project => self.edit_project()?,
            KeyCode::Char('d') | KeyCode::Delete if has_selected_project => {
                self.is_showing_deletion_alert_dialog = true;
            }
            KeyCode::Char('D') if has_selected_project => self.delete_project()?,
            _ => return Ok(KeyEventResult::Unused),
        }

        Ok(KeyEventResult::Consumed)
    }

    fn handle_deletion_alert_dialog_key_event(
        &mut self,
        key_event: KeyEvent,
    ) -> anyhow::Result<KeyEventResult> {
        match AlertDialog::handle_key_code(key_event.code) {
            AlertDialogEvent::Confirm => {
                self.delete_project()?;
                self.is_showing_deletion_alert_dialog = false;
            }
            AlertDialogEvent::Cancel => {
                self.is_showing_deletion_alert_dialog = false;
            }
            AlertDialogEvent::Ignore => {}
        }

        Ok(KeyEventResult::Consumed)
    }

    fn handle_project_form_key_event(
        &mut self,
        key_event: KeyEvent,
    ) -> anyhow::Result<KeyEventResult> {
        let Some(form) = &mut self.project_form else {
            return Err(anyhow::anyhow!("No project form"));
        };

        match form.handle_key_event(key_event) {
            ProjectFormEvent::Create { name, description } => {
                self.insert_project(name.as_str(), description.as_deref())?;
                self.project_form = None;
            }
            ProjectFormEvent::Update {
                id,
                name,
                description,
            } => {
                self.update_project(id, name.as_str(), description.as_deref())?;
                self.project_form = None;
            }
            ProjectFormEvent::Cancel => {
                self.project_form = None;
            }
            ProjectFormEvent::Consumed => {}
        }

        Ok(KeyEventResult::Consumed)
    }

    fn handle_issue_finder_form_key_event(
        &mut self,
        key_event: KeyEvent,
    ) -> anyhow::Result<KeyEventResult> {
        let Some(form) = &mut self.issue_finder_form else {
            return Err(anyhow::anyhow!("No issue finder form"));
        };

        let event = form.handle_key_event(key_event);
        self.handle_issue_finder_event(event)
    }

    fn handle_issue_finder_event(
        &mut self,
        event: IssueFinderEvent,
    ) -> anyhow::Result<KeyEventResult> {
        match event {
            IssueFinderEvent::ProjectFound { project } => {
                self.insert_project(project.name.as_str(), project.description.as_deref())?;
                self.issue_finder_form = None;
            }
            IssueFinderEvent::Failed { error } => return Err(error),
            IssueFinderEvent::Cancel => {
                self.issue_finder_form = None;
            }
            IssueFinderEvent::Consumed => {}
        }

        Ok(KeyEventResult::Consumed)
    }

    fn delete_project(&mut self) -> anyhow::Result<()> {
        let Some(project) = self.get_selected_project() else {
            return Err(anyhow::anyhow!("No selected project"));
        };

        let project_repository = ProjectRepository::new(self.connection);
        project_repository
            .delete(project.id)
            .with_context(|| format!("Could not delete project {}", project.id))?;
        self.refresh_projects()?;

        Ok(())
    }

    fn open_selected_project(&mut self) -> anyhow::Result<()> {
        let Some(project) = self.get_selected_project() else {
            return Err(anyhow::anyhow!("No selected project"));
        };

        let Some(opener) = self.config.opener() else {
            return Ok(());
        };

        open::that(opener.build_url(project.name.as_str())).with_context(|| {
            format!(
                "Could not open project {} using {}",
                project.id,
                opener.name()
            )
        })?;

        Ok(())
    }

    fn edit_project(&mut self) -> anyhow::Result<()> {
        let Some(project) = self.get_selected_project() else {
            return Err(anyhow::anyhow!("No selected project"));
        };

        self.project_form = Some(ProjectForm::new(
            Some(project.id),
            Some(project.name.clone()),
            project.description.clone(),
        ));

        Ok(())
    }

    fn insert_project(&mut self, name: &str, description: Option<&str>) -> anyhow::Result<()> {
        let project_repository = ProjectRepository::new(self.connection);
        project_repository
            .insert(name, description)
            .with_context(|| format!("Could not create project {name}"))?;
        self.refresh_projects()?;

        Ok(())
    }

    fn update_project(
        &mut self,
        id: ProjectId,
        name: &str,
        description: Option<&str>,
    ) -> anyhow::Result<()> {
        let project_repository = ProjectRepository::new(self.connection);
        let project = Project::new(id, name, description);

        project_repository
            .update(&project)
            .with_context(|| format!("Could not update project {id}"))?;
        self.refresh_projects()?;

        Ok(())
    }

    fn refresh_projects(&mut self) -> anyhow::Result<()> {
        let project_repository = ProjectRepository::new(self.connection);

        self.projects = project_repository
            .list()
            .with_context(|| "Could not load projects".to_string())?;

        Ok(())
    }

    fn get_selected_project(&self) -> Option<&Project> {
        let selected_index = self.table_state.selected()?;

        self.projects.get(selected_index)
    }

    /// Get all keybinds for this component.
    ///
    /// # Errors
    /// Returns an error if looking up the configuration fails
    pub fn get_keybinds(&self) -> anyhow::Result<Vec<Keybind>> {
        let mut binds = vec![
            Keybind::new("s".to_string(), "Configure settings".to_string()),
            Keybind::new("e".to_string(), "Edit project".to_string()),
            Keybind::new("d".to_string(), "Delete project".to_string()),
            Keybind::new("delete".to_string(), "Delete project".to_string()),
            Keybind::new("D".to_string(), "Force delete project".to_string()),
            Keybind::new("k".to_string(), "Select previous row".to_string()),
            Keybind::new("↑".to_string(), "Select previous row".to_string()),
            Keybind::new("j".to_string(), "Select next row".to_string()),
            Keybind::new("↓".to_string(), "Select next row".to_string()),
            Keybind::new("g".to_string(), "Select first row".to_string()),
            Keybind::new("home".to_string(), "Select first row".to_string()),
            Keybind::new("G".to_string(), "Select last row".to_string()),
            Keybind::new("end".to_string(), "Select last row".to_string()),
            Keybind::new("ctrl+u".to_string(), "Scroll up half a page".to_string()),
            Keybind::new("ctrl+d".to_string(), "Scroll down half a page".to_string()),
            Keybind::new("page up".to_string(), "Scroll up a page".to_string()),
            Keybind::new("page down".to_string(), "Scroll down a page".to_string()),
        ];

        if let Some(issue_tracker) = self.config.issue_tracker() {
            let description = match issue_tracker {
                IssueTracker::Jira { .. } => "Add from Jira",
            };

            binds.insert(0, Keybind::new("a".to_string(), description.to_string()));

            binds.insert(
                1,
                Keybind::new("A".to_string(), "Manually add a new project".to_string()),
            );
        } else {
            binds.insert(
                0,
                Keybind::new("a".to_string(), "Add a new project".to_string()),
            );
        }

        if let Some(opener) = self.config.opener() {
            binds.push(Keybind::new(
                "o".to_string(),
                format!("Open in {}", opener.name()),
            ));
        }

        Ok(binds)
    }

    #[must_use]
    pub fn get_keybinds_hint_text() -> Vec<Span<'static>> {
        vec![
            " Use ".into(),
            "a".blue().bold(),
            " to add a new project".into(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::db_test_context::DBTestContext;
    use crossterm::event::KeyModifiers;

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

        context
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    #[serial_test::serial]
    fn get_keybinds() {
        let context = initialize_context();
        let table = ProjectTable::new(context.connection()).unwrap();

        let keybinds: Vec<String> = table
            .get_keybinds()
            .unwrap()
            .iter()
            .map(|key| format!("{key}"))
            .collect();

        let joined = keybinds.join(" ");
        let opener = table
            .config
            .opener()
            .as_ref()
            .map_or_else(String::new, |opener| {
                format!(" o - Open in {}", opener.name())
            });
        let add_project = if table.config.issue_tracker().is_some() {
            "a - Add from Jira A - Manually add a new project"
        } else {
            "a - Add a new project"
        };

        assert_eq!(
            joined,
            format!(
                "{add_project} s - Configure settings e - Edit project d - Delete project delete - Delete project D - Force delete project k - Select previous row ↑ - Select previous row j - Select next row ↓ - Select next row g - Select first row home - Select first row G - Select last row end - Select last row ctrl+u - Scroll up half a page ctrl+d - Scroll down half a page page up - Scroll up a page page down - Scroll down a page{opener}"
            )
        );
    }

    #[test]
    #[serial_test::serial]
    fn get_keybinds_hint_text() {
        let keybinds: Vec<String> = ProjectTable::get_keybinds_hint_text()
            .iter()
            .map(|key| format!("{key}"))
            .collect();

        let joined = keybinds.join(" ");

        assert_eq!(joined, " Use  a  to add a new project");
    }

    mod render {
        use super::*;
        use crate::tui::render_test_util::RenderTestUtil;

        #[test]
        #[serial_test::serial]
        fn table_of_projects() {
            let context = initialize_context();
            let mut table = ProjectTable::new(context.connection()).unwrap();
            let area = Rect::new(0, 0, 60, 5);
            let mut buf = Buffer::empty(area);

            table.render(area, &mut buf, true);

            let expected = vec![
                "┏ [1] Projects ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓",
                "┃Another project With a description                        ┃",
                "┃One more        With some other text                      ┃",
                "┃Project A                                                 ┃",
                "┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛",
            ];

            RenderTestUtil::assert_eq(expected, &buf);
        }

        #[test]
        #[serial_test::serial]
        fn project_form() {
            let context = initialize_context();
            let mut table =
                ProjectTable::new_with_config(context.connection(), ConfigMetadata::default())
                    .unwrap();
            table.handle_key_event(key(KeyCode::Char('a'))).unwrap();
            let area = Rect::new(0, 0, 70, 17);
            let mut buf = Buffer::empty(area);

            table.render(area, &mut buf, true);

            let expected = vec![
                "┏ [1] Projects ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓",
                "┃Another project With a description                                  ┃",
                "┃One more        With some other text                                ┃",
                "┃Project A                                                           ┃",
                "┃   ┌──────────────────────────────────────────────────────── Esc ┐  ┃",
                "┃   │┌Name───────────────────────────────────────────────────────┐│  ┃",
                "┃   ││                                                           ││  ┃",
                "┃   │└───────────────────────────────────────────────────────────┘│  ┃",
                "┃   │┌Description────────────────────────────────────────────────┐│  ┃",
                "┃   ││                                                           ││  ┃",
                "┃   ││                                                           ││  ┃",
                "┃   ││                                                           ││  ┃",
                "┃   │└───────────────────────────────────────────────────────────┘│  ┃",
                "┃   └─────────────────────────────────────────────────────────────┘  ┃",
                "┃                                                                    ┃",
                "┃                                                                    ┃",
                "┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛",
            ];

            RenderTestUtil::assert_eq(expected, &buf);
        }

        #[test]
        #[serial_test::serial]
        fn delete_dialog() {
            let context = initialize_context();
            let mut table = ProjectTable::new(context.connection()).unwrap();
            table.handle_key_event(key(KeyCode::Down)).unwrap();
            table.handle_key_event(key(KeyCode::Char('d'))).unwrap();
            let area = Rect::new(0, 0, 70, 13);
            let mut buf = Buffer::empty(area);

            table.render(area, &mut buf, true);

            let expected = vec![
                "┏ [1] Projects ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓",
                "┃Another project With a description                                  ┃",
                "┃One more        With some other text                                ┃",
                "┃Project A                                                           ┃",
                "┃    ┌───────────────────────────────────────────────────── Esc ┐    ┃",
                "┃    │You are about to delete a project                         │    ┃",
                "┃    │                                                          │    ┃",
                "┃    │                                                          │    ┃",
                "┃    │                                                          │    ┃",
                "┃    └────────────────y to delete, n to cancel ─────────────────┘    ┃",
                "┃                                                                    ┃",
                "┃                                                                    ┃",
                "┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛",
            ];

            RenderTestUtil::assert_eq(expected, &buf);
        }
    }

    mod handle_key_event {
        use super::*;

        #[test]
        #[serial_test::serial]
        fn is_showing_delete_alert_dialog() {
            let context = initialize_context();
            let mut table = ProjectTable::new(context.connection()).unwrap();

            // Select first row and press 'd' to show delete dialog
            assert!(!table.is_showing_deletion_alert_dialog);
            table.handle_key_event(key(KeyCode::Down)).unwrap();
            table.handle_key_event(key(KeyCode::Char('d'))).unwrap();
            assert!(table.is_showing_deletion_alert_dialog);

            // Verify keys unused by the dialog doesn't close it
            let event = table.handle_key_event(key(KeyCode::Char('x'))).unwrap();
            assert_eq!(event, KeyEventResult::Consumed);
            assert!(table.is_showing_deletion_alert_dialog);

            // Verify that the dialog can be closed and that it does not trigger deletion
            let event = table.handle_key_event(key(KeyCode::Char('n'))).unwrap();
            assert_eq!(event, KeyEventResult::Consumed);
            assert!(!table.is_showing_deletion_alert_dialog);
            assert_eq!(table.projects.len(), 3);

            // Press 'd' to show delete dialog
            table.handle_key_event(key(KeyCode::Char('d'))).unwrap();
            assert!(table.is_showing_deletion_alert_dialog);

            // Verify that confirming deletion deletes a project
            table.handle_key_event(key(KeyCode::Char('y'))).unwrap();
            assert!(!table.is_showing_deletion_alert_dialog);
            assert_eq!(table.projects.len(), 2);
        }

        #[test]
        #[serial_test::serial]
        fn is_showing_project_form() {
            let context = initialize_context();
            let mut table =
                ProjectTable::new_with_config(context.connection(), ConfigMetadata::default())
                    .unwrap();

            // Press 'a' to show project form
            assert!(table.project_form.is_none());
            table.handle_key_event(key(KeyCode::Char('a'))).unwrap();
            assert!(table.project_form.is_some());

            // Verify that typing text is consumed by the form
            let event = table.handle_key_event(key(KeyCode::Char('u'))).unwrap();
            assert_eq!(event, KeyEventResult::Consumed);
            assert!(table.project_form.is_some());

            // Verify that pressing Esc closes the form
            let event = table.handle_key_event(key(KeyCode::Esc)).unwrap();
            assert_eq!(event, KeyEventResult::Consumed);
            assert!(table.project_form.is_none());

            // Press 'a' to show project form
            table.handle_key_event(key(KeyCode::Char('a'))).unwrap();
            assert!(table.project_form.is_some());

            // Fill out description
            table.handle_key_event(key(KeyCode::Tab)).unwrap();
            table.handle_key_event(key(KeyCode::Char('a'))).unwrap();

            // Verify that name is required
            table.handle_key_event(key(KeyCode::Enter)).unwrap();
            assert!(table.project_form.is_some());

            // Fill out name
            table.handle_key_event(key(KeyCode::Tab)).unwrap();
            table.handle_key_event(key(KeyCode::Char('a'))).unwrap();
            assert!(table.project_form.is_some());

            // Verify that saving the form closes it
            table.handle_key_event(key(KeyCode::Enter)).unwrap();
            assert!(table.project_form.is_none());
        }

        #[test]
        #[serial_test::serial]
        fn edit_project() {
            let context = initialize_context();
            let mut table = ProjectTable::new(context.connection()).unwrap();

            // Select first row and press 'e' to show the edit dialog
            assert!(!table.is_showing_deletion_alert_dialog);
            table.handle_key_event(key(KeyCode::Down)).unwrap();
            table.handle_key_event(key(KeyCode::Char('e'))).unwrap();
            assert!(table.project_form.is_some());

            // Immediately submit without changing anything
            table.handle_key_event(key(KeyCode::Enter)).unwrap();
            let first = table.projects.first().unwrap();
            let second = table.projects.get(1).unwrap();
            let third = table.projects.get(2).unwrap();

            // Verify that nothing changed
            assert_eq!(first.name, "Another project");
            assert_eq!(first.description, Some("With a description".to_string()));
            assert_eq!(second.name, "One more");
            assert_eq!(second.description, Some("With some other text".to_string()));
            assert_eq!(third.name, "Project A",);
            assert!(third.description.is_none());

            // Test that description can be cleared
            table.handle_key_event(key(KeyCode::Char('e'))).unwrap();
            assert!(table.project_form.is_some());
            table.handle_key_event(key(KeyCode::Tab)).unwrap();
            for _i in 0.."With a description".len() {
                table.handle_key_event(key(KeyCode::Delete)).unwrap();
            }
            table.handle_key_event(key(KeyCode::Enter)).unwrap();

            let first = table.projects.first().unwrap();
            let second = table.projects.get(1).unwrap();
            let third = table.projects.get(2).unwrap();

            // Verify that the description was set to None
            assert_eq!(first.name, "Another project");
            assert!(first.description.is_none());
            assert_eq!(second.name, "One more");
            assert_eq!(second.description, Some("With some other text".to_string()));
            assert_eq!(third.name, "Project A",);
            assert!(third.description.is_none());

            // Test that both fields can be modified
            table.handle_key_event(key(KeyCode::Char('e'))).unwrap();
            assert!(table.project_form.is_some());
            table.handle_key_event(key(KeyCode::Char('x'))).unwrap();
            table.handle_key_event(key(KeyCode::Tab)).unwrap();
            table.handle_key_event(key(KeyCode::Char('y'))).unwrap();
            table.handle_key_event(key(KeyCode::Enter)).unwrap();

            let first = table.projects.first().unwrap();
            let second = table.projects.get(1).unwrap();
            let third = table.projects.get(2).unwrap();

            // Verify that both fields have been modified and that sorting has changed
            assert_eq!(first.name, "One more");
            assert_eq!(first.description, Some("With some other text".to_string()));
            assert_eq!(second.name, "Project A",);
            assert!(second.description.is_none());
            assert_eq!(third.name, "xAnother project");
            assert_eq!(third.description, Some("y".to_string()));
        }

        #[test]
        #[serial_test::serial]
        fn navigation() {
            let context = initialize_context();
            let mut table = ProjectTable::new(context.connection()).unwrap();

            assert!(table.get_selected_project().is_none());
            table.handle_key_event(key(KeyCode::Char('j'))).unwrap();
            assert!(table.get_selected_project().is_some());

            // Projects are ordered by name, so the order is:
            // id = 2
            // id = 3
            // id = 1

            // Navigate down with 'j'
            let event = table.handle_key_event(key(KeyCode::Char('j'))).unwrap();
            assert_eq!(event, KeyEventResult::Consumed);
            let selected_project = table.get_selected_project().unwrap();
            assert_eq!(selected_project.id, ProjectId(3));

            // Navigate up with 'k'
            let event = table.handle_key_event(key(KeyCode::Char('k'))).unwrap();
            assert_eq!(event, KeyEventResult::Consumed);
            let selected_project = table.get_selected_project().unwrap();
            assert_eq!(selected_project.id, ProjectId(2));

            // Navigate down with arrow down
            let event = table.handle_key_event(key(KeyCode::Down)).unwrap();
            assert_eq!(event, KeyEventResult::Consumed);
            let selected_project = table.get_selected_project().unwrap();
            assert_eq!(selected_project.id, ProjectId(3));

            // Navigate up with arrow up
            let event = table.handle_key_event(key(KeyCode::Up)).unwrap();
            assert_eq!(event, KeyEventResult::Consumed);
            let selected_project = table.get_selected_project().unwrap();
            assert_eq!(selected_project.id, ProjectId(2));
        }

        #[test]
        #[serial_test::serial]
        fn force_delete() {
            let context = initialize_context();
            let mut table = ProjectTable::new(context.connection()).unwrap();

            assert_eq!(table.projects.len(), 3);

            // Select first row
            table.handle_key_event(key(KeyCode::Char('j'))).unwrap();

            // Force delete with 'D' key
            table.handle_key_event(key(KeyCode::Char('D'))).unwrap();

            assert_eq!(table.projects.len(), 2);
            assert_eq!(table.projects.first().unwrap().id, ProjectId(3));
            assert_eq!(table.projects.get(1).unwrap().id, ProjectId(1));
        }

        #[test]
        #[serial_test::serial]
        fn unused_key() {
            let context = initialize_context();
            let mut table = ProjectTable::new(context.connection()).unwrap();

            let event = table.handle_key_event(key(KeyCode::Char('w'))).unwrap();
            assert_eq!(event, KeyEventResult::Unused);
        }
    }
}
