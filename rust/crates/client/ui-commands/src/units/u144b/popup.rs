use std::rc::Rc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confirmation {
    pub title: String,
    pub description: String,
    pub acknowledge_label: String,
    pub cancel_label: String,
    pub confirm_label: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OptionRow {
    pub id: String,
    pub label: String,
    pub badge: Option<String>,
    pub detail: Option<String>,
    pub group: Option<Group>,
    pub active: bool,
    pub confirmation: Option<Confirmation>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchLabels {
    pub placeholder: String,
    pub empty: String,
    pub no_results: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loading {
    Pending,
    Ready,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opening(u64);

pub struct Load<C> {
    pub opening: Opening,
    pub context: Rc<C>,
}

pub struct Select<C> {
    pub opening: Opening,
    pub row: OptionRow,
    pub context: Rc<C>,
}

pub trait Search {
    fn rank(&self, rows: &[&OptionRow], query: &str) -> Vec<usize>;
}

pub struct Panel<C, Token> {
    opening: Opening,
    context: Rc<C>,
    token: Token,
    pub command: String,
    pub search_labels: Option<SearchLabels>,
    pub loading: Loading,
    pub search: String,
    pub highlight: usize,
    pub submitting: bool,
    pub confirming: Option<OptionRow>,
    pub acknowledged: bool,
    pub error: Option<String>,
    options: Vec<OptionRow>,
}

pub struct Popup<C, Token, S> {
    sequence: u64,
    panel: Option<Panel<C, Token>>,
    search: S,
}

impl<C, Token, S: Search> Popup<C, Token, S> {
    pub fn new(search: S) -> Self {
        Self {
            sequence: 0,
            panel: None,
            search,
        }
    }

    pub fn panel(&self) -> Option<&Panel<C, Token>> {
        self.panel.as_ref()
    }

    pub fn open(
        &mut self,
        command: String,
        context: C,
        token: Token,
        labels: Option<SearchLabels>,
    ) -> (Option<Opening>, Load<C>) {
        self.sequence += 1;
        let opening = Opening(self.sequence);
        let context = Rc::new(context);
        let previous = self
            .panel
            .replace(Panel {
                opening,
                context: context.clone(),
                token,
                command,
                search_labels: labels,
                loading: Loading::Pending,
                search: String::new(),
                highlight: 0,
                submitting: false,
                confirming: None,
                acknowledged: false,
                error: None,
                options: Vec::new(),
            })
            .map(|panel| panel.opening);
        (previous, Load { opening, context })
    }

    pub fn dismiss(&mut self) -> Option<Opening> {
        self.panel.take().map(|panel| panel.opening)
    }

    pub fn loaded(&mut self, opening: Opening, result: Result<Vec<OptionRow>, String>) {
        let Some(panel) = self
            .panel
            .as_mut()
            .filter(|panel| panel.opening == opening && panel.loading == Loading::Pending)
        else {
            return;
        };
        match result {
            Ok(rows) => {
                panel.loading = Loading::Ready;
                panel.options = rows;
                panel.highlight = visible(&panel.options, &panel.search, &self.search)
                    .iter()
                    .position(|row| row.active)
                    .unwrap_or(0);
            }
            Err(error) => {
                panel.loading = Loading::Failed;
                panel.error = Some(error);
                panel.options.clear();
                panel.highlight = 0;
            }
        }
    }

    pub fn retry(&mut self) -> Option<Load<C>> {
        let panel = self.panel.as_mut()?;
        if panel.loading != Loading::Failed {
            return None;
        }
        panel.loading = Loading::Pending;
        panel.error = None;
        Some(Load {
            opening: panel.opening,
            context: panel.context.clone(),
        })
    }

    pub fn search(&mut self, query: String) {
        if let Some(panel) = self.panel.as_mut()
            && !panel.submitting
            && panel.confirming.is_none()
            && query != panel.search
        {
            panel.search = query;
            panel.highlight = 0;
        }
    }

    pub fn rows(&self) -> Vec<&OptionRow> {
        self.panel.as_ref().map_or_else(Vec::new, |panel| {
            visible(&panel.options, &panel.search, &self.search)
        })
    }

    pub fn navigate(&mut self, forward: bool) {
        if let Some(panel) = self.interactive() {
            let index = panel.highlight;
            let len = self.rows().len();
            if len > 0 {
                self.highlight(if forward {
                    (index + 1) % len
                } else {
                    (index + len - 1) % len
                });
            }
        }
    }

    pub fn highlight(&mut self, index: usize) {
        if self.interactive().is_some() && index < self.rows().len() {
            self.panel.as_mut().unwrap().highlight = index;
        }
    }

    pub fn select(&mut self, index: usize) -> Option<Select<C>> {
        self.interactive()?;
        let row = (*self.rows().get(index)?).clone();
        let panel = self.panel.as_mut()?;
        if row.confirmation.is_some() {
            panel.confirming = Some(row);
            panel.acknowledged = false;
            panel.error = None;
            return None;
        }
        Some(begin_select(panel, row))
    }

    pub fn acknowledge(&mut self, checked: bool) {
        if let Some(panel) = self.panel.as_mut()
            && panel.confirming.is_some()
            && !panel.submitting
        {
            panel.acknowledged = checked;
        }
    }

    pub fn cancel_confirmation(&mut self) {
        if let Some(panel) = self.panel.as_mut()
            && !panel.submitting
        {
            panel.confirming = None;
            panel.acknowledged = false;
        }
    }

    pub fn confirm(&mut self) -> Option<Select<C>> {
        let panel = self.panel.as_mut()?;
        if !panel.acknowledged || panel.submitting {
            return None;
        }
        let row = panel.confirming.take()?;
        Some(begin_select(panel, row))
    }

    pub fn settled(&mut self, opening: Opening, result: Result<(), String>) -> Option<Token> {
        let panel = self
            .panel
            .as_mut()
            .filter(|panel| panel.opening == opening && panel.submitting)?;
        if let Err(error) = result {
            panel.submitting = false;
            panel.error = Some(error);
            return None;
        }
        self.panel.take().map(|panel| panel.token)
    }

    fn interactive(&self) -> Option<&Panel<C, Token>> {
        self.panel.as_ref().filter(|panel| {
            panel.loading == Loading::Ready && !panel.submitting && panel.confirming.is_none()
        })
    }
}

fn begin_select<C, Token>(panel: &mut Panel<C, Token>, row: OptionRow) -> Select<C> {
    panel.submitting = true;
    panel.confirming = None;
    panel.acknowledged = false;
    panel.error = None;
    Select {
        opening: panel.opening,
        row,
        context: panel.context.clone(),
    }
}

fn visible<'a>(options: &'a [OptionRow], query: &str, search: &impl Search) -> Vec<&'a OptionRow> {
    let mut groups: Vec<(Option<&str>, Vec<&OptionRow>)> = Vec::new();
    for row in options {
        let name = row.group.as_ref().map(|group| group.name.as_str());
        if let Some((_, rows)) = groups.iter_mut().find(|(key, _)| *key == name) {
            rows.push(row);
        } else {
            groups.push((name, vec![row]));
        }
    }
    groups
        .into_iter()
        .flat_map(|(_, rows)| {
            if query.trim().is_empty() {
                rows
            } else {
                search
                    .rank(&rows, query)
                    .into_iter()
                    .filter_map(|index| rows.get(index).copied())
                    .collect()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestSearch;
    impl Search for TestSearch {
        fn rank(&self, rows: &[&OptionRow], query: &str) -> Vec<usize> {
            rows.iter()
                .enumerate()
                .filter(|(_, row)| row.label.contains(query))
                .map(|(i, _)| i)
                .collect()
        }
    }

    #[test]
    fn acknowledgement_is_required_and_stale_selection_cannot_consume_a_token() {
        let mut popup = Popup::new(TestSearch);
        let (_, load) = popup.open("mode".into(), 42, "token-a", None);
        let confirmation = Confirmation {
            title: "title".into(),
            description: "description".into(),
            acknowledge_label: "accept".into(),
            cancel_label: "cancel".into(),
            confirm_label: "confirm".into(),
        };
        popup.loaded(
            load.opening,
            Ok(vec![
                OptionRow {
                    label: "Low".into(),
                    ..OptionRow::default()
                },
                OptionRow {
                    label: "High".into(),
                    active: true,
                    confirmation: Some(confirmation),
                    ..OptionRow::default()
                },
            ]),
        );
        assert_eq!(popup.panel().unwrap().highlight, 1);
        assert!(popup.select(1).is_none());
        assert!(popup.confirm().is_none());
        popup.acknowledge(true);
        let selection = popup.confirm().unwrap();
        assert_eq!(*selection.context, 42);
        let (cancel, later) = popup.open("mode".into(), 43, "token-b", None);
        assert_eq!(cancel, Some(selection.opening));
        assert_eq!(popup.settled(selection.opening, Ok(())), None);
        popup.loaded(
            later.opening,
            Ok(vec![OptionRow {
                label: "Low".into(),
                ..OptionRow::default()
            }]),
        );
        let selection = popup.select(0).unwrap();
        assert_eq!(popup.settled(selection.opening, Ok(())), Some("token-b"));
        assert!(popup.panel().is_none());
    }
}
