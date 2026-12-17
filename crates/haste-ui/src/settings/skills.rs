use super::*;
use haste_core::skills::{self as store, Skill};

pub(super) struct Library {
    saved: Vec<Skill>,
    suggestions: Vec<(Vec<String>, u32)>,
    error: Option<String>,
    draft: Option<Draft>,
    deleting: Option<String>,
}

impl Library {
    pub fn new() -> Self {
        Self {
            saved: Vec::new(),
            suggestions: Vec::new(),
            error: None,
            draft: None,
            deleting: None,
        }
    }

    pub fn refresh(&mut self) {
        self.deleting = None;
        self.error = None;
        self.saved = match store::list() {
            Ok(saved) => saved,
            Err(e) => {
                self.error = Some(e.message);
                Vec::new()
            }
        };
        self.suggestions = match store::suggestions() {
            Ok(suggestions) => suggestions,
            Err(e) => {
                self.error.get_or_insert(e.message);
                Vec::new()
            }
        };
    }

    fn begin(&mut self, name: Option<&str>, commands: Vec<String>) {
        self.deleting = None;
        self.draft = Some(Draft {
            name: TextEdit::new(name.unwrap_or_default()),
            existing: name.is_some(),
            commands,
            step: TextEdit::new(""),
            editing: None,
        });
    }
}

struct Draft {
    name: TextEdit,
    existing: bool,
    commands: Vec<String>,
    step: TextEdit,
    editing: Option<usize>,
}

impl Draft {
    fn cancel_step(&mut self) {
        self.step = TextEdit::new("");
        self.editing = None;
    }

    fn commit_step(&mut self) -> Result<(), &'static str> {
        let step = self.step.text.trim();
        if step.is_empty() {
            return Err("Enter a command first.");
        }
        if let Some(index) = self.editing {
            self.commands[index] = step.into();
        } else if self.commands.len() < 12 {
            self.commands.push(step.into());
        } else {
            return Err("A skill can have at most 12 commands.");
        }
        self.cancel_step();
        Ok(())
    }
}

fn draft(s: &mut SettingsState) -> &mut Draft {
    s.library.draft.as_mut().expect("skill editor open")
}

fn save(s: &mut SettingsState) {
    let Some(editor) = &mut s.library.draft else {
        return;
    };
    let name = editor.name.text.trim();
    if name.is_empty() {
        s.notice = Some("Give this skill a name you can say aloud.".into());
        return;
    }
    // The store replaces names case-insensitively. Never allow a new skill
    // (including a promoted one) to silently replace an existing workflow.
    let current = match store::list() {
        Ok(saved) => saved,
        Err(e) => {
            s.notice = Some(e.message);
            return;
        }
    };
    let canonical = name.to_lowercase();
    let exists = current
        .iter()
        .any(|skill| skill.name.to_lowercase() == canonical);
    if exists != editor.existing {
        s.notice = Some(
            if exists {
                "That name is taken. Choose another or edit the saved skill."
            } else {
                "That skill was removed. Cancel and refresh your library."
            }
            .into(),
        );
        return;
    }
    if editor.editing.is_some() || !editor.step.text.trim().is_empty() {
        if let Err(error) = editor.commit_step() {
            s.notice = Some(error.into());
            return;
        }
    }
    let name = editor.name.text.trim();
    if let Err(e) = store::save(name, editor.commands.clone()) {
        s.notice = Some(e.message);
        return;
    }
    s.notice = Some(format!("Skill saved. Say “run {name}” to use it."));
    s.library.draft = None;
    s.library.refresh();
}

pub(super) fn promote(s: &mut SettingsState, id: &str) {
    if s.library.draft.is_some() {
        s.notice = Some("Save or cancel the open skill before creating another.".into());
        s.navigate(Tab::Skills);
        return;
    }
    let Some(task) = s.history.iter().find(|task| task.id == id) else {
        return;
    };
    let commands = haste_core::agent::direct::split_commands(&task.transcript);
    s.library.begin(None, commands);
    s.navigate(Tab::Skills);
}

fn editor(d: &Draft, p: Paint) -> El {
    let title = if d.existing {
        "Edit skill"
    } else {
        "Teach a skill"
    };
    let mut content = p.surface("skill-draft").padding(16.0).gap(12.0);
    if d.existing {
        content = content.child(p.value(&d.name.text));
    } else {
        content = content.child(p.field("Skill name", &d.name, |s| &mut draft(s).name));
    }
    content = content.child(p.caption("Add up to 12 direct commands in order. For example, open Notepad, then open {count} new tabs in Brave. No clipboard actions, text entry or scripts."));
    for (i, command) in d.commands.iter().enumerate() {
        let mut line = row()
            .gap(8.0)
            .center_y()
            .child(p.caption(&(i + 1).to_string()))
            .child(
                text(command.as_str())
                    .min_w(0.0)
                    .grow(1.0)
                    .wrap()
                    .font(p.k.ty.ui)
                    .color(p.k.c.text_base),
            );
        if d.editing.is_none() {
            if i > 0 {
                line = line.child(
                    p.button("Up", move |s| draft(s).commands.swap(i, i - 1))
                        .label(format!("Move command {} up", i + 1)),
                );
            }
            line = line
                .child(
                    p.button("Edit", move |s| {
                        let d = draft(s);
                        if !d.step.text.trim().is_empty() {
                            s.notice = Some(
                                "Add or clear your current command before editing a step.".into(),
                            );
                            return;
                        }
                        d.step = TextEdit::new(&d.commands[i]);
                        d.editing = Some(i);
                    })
                    .label(format!("Edit command {}", i + 1)),
                )
                .child(
                    p.button("Remove", move |s| {
                        draft(s).commands.remove(i);
                    })
                    .label(format!("Remove command {}", i + 1)),
                );
        } else if d.editing == Some(i) {
            line = line.child(p.caption("Editing"));
        }
        content = content.child(line);
    }
    let mut step = row()
        .gap(8.0)
        .center_y()
        .child(
            p.field("Command", &d.step, |s| &mut draft(s).step)
                .grow(1.0)
                .min_w(0.0),
        )
        .child(p.button(
            if d.editing.is_some() {
                "Update step"
            } else {
                "Add step"
            },
            |s| {
                if let Err(error) = draft(s).commit_step() {
                    s.notice = Some(error.into());
                }
            },
        ));
    if d.editing.is_some() {
        step = step.child(p.button("Discard edit", |s| draft(s).cancel_step()));
    }
    content = content.child(step)
        .child(p.caption("For a skill named Workspace, say “run Workspace three” to use 3 for {count}. Counts range from 1 to 20 and default to 1."))
        .child(row().center_y().gap(8.0).child(spacer())
            .child(p.button("Cancel", |s| s.library.draft = None))
            .child(p.button("Save skill", save)));
    p.page("skill-editor").child(p.section(title, content))
}

fn saved(s: &SettingsState, p: Paint, skill: &Skill, index: usize) -> El {
    let actions = if s.library.deleting.as_deref() == Some(&skill.name) {
        row()
            .gap(8.0)
            .child(p.button("Cancel", |s| s.library.deleting = None))
            .child(p.button("Delete skill", |s| {
                let Some(name) = s.library.deleting.take() else {
                    return;
                };
                match store::remove(&name) {
                    Ok(()) => s.library.refresh(),
                    Err(e) => s.notice = Some(e.message),
                }
            }))
    } else {
        row()
            .gap(8.0)
            .child(
                p.button("Edit", move |s| {
                    let skill = s.library.saved[index].clone();
                    s.library.begin(Some(&skill.name), skill.commands);
                })
                .label(format!("Edit {}", skill.name)),
            )
            .child(
                p.button("Delete", move |s| {
                    s.library.deleting = Some(s.library.saved[index].name.clone())
                })
                .label(format!("Delete {}", skill.name)),
            )
    };
    p.item(&BOOK, &skill.name, &skill.commands.join(" → "), actions)
}

fn export(s: &mut SettingsState) {
    let records: Vec<_> = s
        .library
        .saved
        .iter()
        .map(|skill| serde_json::json!({"name": skill.name, "commands": skill.commands}))
        .collect();
    s.notice = Some(data::export_json("skills", &records));
}

pub(super) fn page(s: &SettingsState, p: Paint) -> El {
    let library = &s.library;
    if let Some(draft) = &library.draft {
        return editor(draft, p);
    }
    let mut actions = row()
        .center_y()
        .gap(8.0)
        .child(p.button("Teach a skill", |s| s.library.begin(None, Vec::new())))
        .child(spacer());
    if !library.saved.is_empty() {
        actions = actions.child(p.button("Export skills", export));
    }
    actions = actions.child(p.button("Refresh", |s| s.library.refresh()));
    let mut page = p.page("skills").child(actions);
    if let Some(error) = &library.error {
        page = page.child(p.caption(error));
    }
    let saved_list = if library.saved.is_empty() {
        p.caption("Name a sequence of commands, then say “run” followed by its name. You can also start from a completed task in History.")
    } else {
        p.group(
            "saved-skills",
            library
                .saved
                .iter()
                .enumerate()
                .map(|(i, skill)| saved(s, p, skill, i)),
        )
    };
    page = page.child(p.section("Your skills", saved_list));
    let suggestions = if library.suggestions.is_empty() {
        p.caption(if s.settings.learning {
            "Repeated successful commands can appear here. Review and name a suggestion to save it."
        } else {
            "Learning is off. Enable it in Privacy & Safety to get suggestions."
        })
    } else {
        p.group(
            "suggestions",
            library
                .suggestions
                .iter()
                .enumerate()
                .map(|(i, (commands, n))| {
                    p.item(
                        &ROUTE,
                        &format!("Used {n} times"),
                        &commands.join(" → "),
                        p.button("Review", move |s| {
                            s.library.begin(None, s.library.suggestions[i].0.clone());
                        })
                        .label(format!("Review suggestion {}", i + 1)),
                    )
                }),
        )
    };
    page.child(p.section("Suggested skills", suggestions))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_a_full_skill_replaces_only_the_selected_step() {
        let mut library = Library::new();
        library.begin(Some("Workspace"), vec!["Open Notepad".into(); 12]);
        let d = library.draft.as_mut().unwrap();
        d.step = TextEdit::new("Open {count} new tabs in Brave");
        assert!(d.commit_step().is_err());
        d.editing = Some(3);
        d.commit_step().unwrap();
        assert_eq!(d.commands[3], "Open {count} new tabs in Brave");
        assert_eq!(d.commands[4], "Open Notepad");
        assert_eq!(d.commands.len(), 12);
    }
}
