use super::*;
use haste_core::projects::{alias_key, validate_alias, validate_root, MAX_ROOTS};

pub(super) struct Editor {
    root: TextEdit,
    name: TextEdit,
    url: TextEdit,
    checking: bool,
    root_error: Option<String>,
    alias_error: Option<String>,
}

impl Editor {
    pub(super) fn new() -> Self {
        Self {
            root: TextEdit::new(""),
            name: TextEdit::new(""),
            url: TextEdit::new(""),
            checking: false,
            root_error: None,
            alias_error: None,
        }
    }
}

fn request_root(s: &mut SettingsState) {
    let editor = &mut s.projects;
    if s.settings.project_roots.len() >= MAX_ROOTS {
        editor.root_error = Some(format!(
            "Remove a folder first. You can add up to {MAX_ROOTS}."
        ));
        return;
    }
    editor.root_error = None;
    editor.checking = true;
    s.emit(UiAction::AddProjectRoot(s.projects.root.text.clone()));
}

pub(crate) fn add_project_root(
    input: String,
    app: rune::AppHandle<SettingsState>,
    activity: Option<tokio::sync::mpsc::Sender<()>>,
) {
    background(
        app,
        activity,
        move || {
            // Explorer's Copy as path wraps the entire path in quotes.
            let path = input.trim();
            let path = path
                .strip_prefix('"')
                .and_then(|p| p.strip_suffix('"'))
                .unwrap_or(path);
            let result = validate_root(path);
            (input, result)
        },
        |s, result| {
            let editor = &mut s.projects;
            editor.checking = false;
            let Some((input, result)) = result else {
                editor.root_error = Some("Couldn’t check this folder. Try again.".into());
                return;
            };
            if editor.root.text != input {
                return;
            }
            match result {
                Err(error) => editor.root_error = Some(error.message),
                Ok(path)
                    if s.settings
                        .project_roots
                        .iter()
                        .any(|root| root.eq_ignore_ascii_case(&path)) =>
                {
                    editor.root_error = Some("This folder is already listed.".into());
                }
                Ok(path) => {
                    s.settings.project_roots.push(path);
                    editor.root = TextEdit::new("");
                    s.save();
                }
            }
        },
    );
}

fn insert_alias(settings: &mut Settings, name: &str, url: &str) -> Result<(), String> {
    let name = name.trim();
    let canonical = validate_alias(name, url.trim()).map_err(|e| e.message)?;
    let key = alias_key(name);
    if settings
        .repo_aliases
        .keys()
        .any(|other| alias_key(other) == key)
    {
        return Err(
            "That spoken name is already in use. Remove the old alias to replace it.".into(),
        );
    }
    settings.repo_aliases.insert(name.into(), canonical);
    Ok(())
}

fn add_alias(s: &mut SettingsState) {
    let editor = &mut s.projects;
    match insert_alias(&mut s.settings, &editor.name.text, &editor.url.text) {
        Err(message) => editor.alias_error = Some(message),
        Ok(()) => {
            editor.alias_error = None;
            editor.name = TextEdit::new("");
            editor.url = TextEdit::new("");
            s.save();
        }
    }
}

pub(super) fn roots(s: &SettingsState, p: Paint) -> El {
    let editor = &s.projects;
    let mut group = p.surface("project-roots").padding(16.0).gap(10.0)
        .child(p.caption("Add a local Git project or a folder of projects. Haste checks the folder and its immediate subfolders for Git remotes."));
    for (index, path) in s.settings.project_roots.iter().enumerate() {
        group = group.child(
            row()
                .center_y()
                .gap(12.0)
                .child(p.caption(path).color(p.k.c.text_base).min_w(0.0).grow(1.0))
                .child(
                    p.button("Remove", move |s| {
                        s.settings.project_roots.remove(index);
                        s.projects.root_error = None;
                        s.save();
                    })
                    .label(format!("Remove folder {path}")),
                ),
        );
    }
    let add = if editor.checking {
        p.caption("Checking…").role("status")
    } else {
        p.button("Add folder", request_root)
    };
    group = group.child(
        row()
            .center_y()
            .gap(8.0)
            .child(
                p.field("Full folder path", &editor.root, |s| {
                    s.projects.root_error = None;
                    &mut s.projects.root
                })
                .min_w(0.0)
                .grow(1.0),
            )
            .child(add),
    );
    if let Some(message) = &editor.root_error {
        group = group.child(p.caption(message).color(p.k.c.danger.fg).role("status"));
    }
    p.section("Project folders", group)
}

pub(super) fn aliases(s: &SettingsState, p: Paint) -> El {
    let editor = &s.projects;
    let mut group = p.surface("repo-aliases").padding(16.0).gap(10.0)
        .child(p.caption("Give a repository a spoken name. Saved aliases take priority over discovered projects. Use an HTTPS or SSH remote without credentials."));
    for (name, url) in &s.settings.repo_aliases {
        let key = name.clone();
        let destination = validate_alias(name, url);
        group = group.child(
            row()
                .center_y()
                .gap(12.0)
                .child(
                    col()
                        .min_w(0.0)
                        .grow(1.0)
                        .gap(2.0)
                        .child(
                            text(name.as_str())
                                .font(p.k.ty.ui_medium)
                                .color(p.k.c.text_base)
                                .wrap(),
                        )
                        .child(
                            p.caption(
                                destination
                                    .as_deref()
                                    .unwrap_or("Invalid alias. Remove it and add a new one."),
                            ),
                        ),
                )
                .child(
                    p.button("Remove", move |s| {
                        s.settings.repo_aliases.remove(&key);
                        s.projects.alias_error = None;
                        s.save();
                    })
                    .label(format!("Remove alias {name}")),
                ),
        );
    }
    group = group.child(
        row()
            .center_y()
            .gap(8.0)
            .child(
                p.field("Spoken name", &editor.name, |s| {
                    s.projects.alias_error = None;
                    &mut s.projects.name
                })
                .w(144.0),
            )
            .child(
                p.field("Repository URL", &editor.url, |s| {
                    s.projects.alias_error = None;
                    &mut s.projects.url
                })
                .min_w(0.0)
                .grow(1.0),
            )
            .child(p.button("Add alias", add_alias)),
    );
    if let Some(message) = &editor.alias_error {
        group = group.child(p.caption(message).color(p.k.c.danger.fg).role("status"));
    }
    p.section("Repository aliases", group)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_ambiguous_or_sensitive_aliases_without_retargeting_existing_names() {
        let mut settings = Settings::default();
        insert_alias(
            &mut settings,
            " My Project ",
            "git@github.com:example/first.git",
        )
        .unwrap();
        assert!(insert_alias(
            &mut settings,
            "my-project",
            "https://github.com/example/second"
        )
        .is_err());
        assert!(insert_alias(
            &mut settings,
            "private",
            "https://token@github.com/example/third"
        )
        .is_err());
        assert_eq!(settings.repo_aliases.len(), 1);
        assert_eq!(
            settings.repo_aliases["My Project"],
            "https://github.com/example/first"
        );
    }
}
