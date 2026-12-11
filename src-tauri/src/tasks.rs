//! Daily task lists, one Markdown file per day: `workspace/tasks/YYYY-MM-DD.md`.
//!
//! The files are plain Markdown checklists so that the agent (and Obsidian, and
//! people) can read and edit them directly:
//!
//! ```markdown
//! # Tasks for Thursday 11 December 2026
//!
//! - [ ] Fix the login bug <!-- id:3fa9c1 repo:dev-diary carried:2026-12-10 -->
//! - [x] Review PR #12 <!-- id:b81e02 -->
//!
//! Anything else in the file is kept as the day's notes.
//! ```
//!
//! The trailing HTML comment holds metadata and is optional: tasks the agent
//! adds without one get an id the next time the app reads the file.

use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub text: String,
    pub done: bool,
    pub repo: Option<String>,
    pub carried_from: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Day {
    pub date: String,
    pub tasks: Vec<Task>,
    pub notes: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DaySummary {
    pub date: String,
    pub total: usize,
    pub done: usize,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TaskPatch {
    pub text: Option<String>,
    pub done: Option<bool>,
    /// `Some("")` clears the repo.
    pub repo: Option<String>,
}

pub struct Tasks {
    dir: PathBuf,
}

impl Tasks {
    pub fn new(dir: PathBuf) -> Self {
        Tasks { dir }
    }

    pub fn file_for(&self, date: &str) -> PathBuf {
        self.dir.join(format!("{date}.md"))
    }

    /// Reads a day. Tasks without ids get one, and the file is rewritten so
    /// the ids stick.
    pub fn day(&self, date: &str) -> AppResult<Day> {
        check_date(date)?;
        let path = self.file_for(date);
        if !path.exists() {
            return Ok(Day {
                date: date.into(),
                ..Default::default()
            });
        }
        let text = std::fs::read_to_string(&path)?;
        let (day, needed_ids) = parse(date, &text);
        if needed_ids {
            self.write(&day)?;
        }
        Ok(day)
    }

    /// Moves every unfinished task from earlier days onto `today`, marking where
    /// it came from. Safe to call as often as you like.
    pub fn roll_over(&self, today: &str) -> AppResult<usize> {
        check_date(today)?;
        let mut moved = Vec::new();
        for date in self.dates()? {
            if date.as_str() >= today {
                continue;
            }
            let mut day = self.day(&date)?;
            let (open, finished): (Vec<Task>, Vec<Task>) =
                day.tasks.drain(..).partition(|t| !t.done);
            if open.is_empty() {
                day.tasks = finished;
                continue;
            }
            day.tasks = finished;
            for mut t in open {
                t.carried_from.get_or_insert_with(|| date.clone());
                moved.push(t);
            }
            if day.tasks.is_empty() && day.notes.trim().is_empty() {
                std::fs::remove_file(self.file_for(&date))?;
            } else {
                self.write(&day)?;
            }
        }
        if moved.is_empty() {
            return Ok(0);
        }
        let n = moved.len();
        let mut day = self.day(today)?;
        // Carried-over tasks go first, oldest first, ahead of today's own.
        moved.append(&mut day.tasks);
        day.tasks = moved;
        self.write(&day)?;
        Ok(n)
    }

    pub fn add(&self, date: &str, text: &str, repo: Option<String>) -> AppResult<Task> {
        let text = clean_text(text)?;
        let mut day = self.day(date)?;
        let task = Task {
            id: new_id(),
            text,
            done: false,
            repo: repo.filter(|r| !r.is_empty()),
            carried_from: None,
        };
        day.tasks.push(task.clone());
        self.write(&day)?;
        Ok(task)
    }

    pub fn update(&self, date: &str, id: &str, patch: TaskPatch) -> AppResult<Task> {
        let mut day = self.day(date)?;
        let t = day
            .tasks
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| AppError::NotFound("task".into()))?;
        if let Some(text) = patch.text {
            t.text = clean_text(&text)?;
        }
        if let Some(done) = patch.done {
            t.done = done;
        }
        if let Some(repo) = patch.repo {
            t.repo = Some(repo).filter(|r| !r.is_empty());
        }
        let t = t.clone();
        self.write(&day)?;
        Ok(t)
    }

    pub fn delete(&self, date: &str, id: &str) -> AppResult<()> {
        let mut day = self.day(date)?;
        day.tasks.retain(|t| t.id != id);
        self.write(&day)
    }

    /// Reorders the day's tasks to match `ids`. Tasks not mentioned keep their
    /// relative order at the end (the agent may have added one meanwhile).
    pub fn reorder(&self, date: &str, ids: &[String]) -> AppResult<()> {
        let mut day = self.day(date)?;
        let pos = |t: &Task| ids.iter().position(|i| *i == t.id).unwrap_or(usize::MAX);
        day.tasks.sort_by_key(pos);
        self.write(&day)
    }

    pub fn set_notes(&self, date: &str, notes: &str) -> AppResult<()> {
        let mut day = self.day(date)?;
        day.notes = notes.trim_end().to_string();
        self.write(&day)
    }

    /// Days that have a file, newest first.
    pub fn history(&self, limit: usize) -> AppResult<Vec<DaySummary>> {
        let mut dates = self.dates()?;
        dates.reverse();
        dates.truncate(limit);
        dates
            .into_iter()
            .map(|d| {
                let day = self.day(&d)?;
                Ok(DaySummary {
                    total: day.tasks.len(),
                    done: day.tasks.iter().filter(|t| t.done).count(),
                    date: d,
                })
            })
            .collect()
    }

    fn dates(&self) -> AppResult<Vec<String>> {
        let mut out = Vec::new();
        if !self.dir.exists() {
            return Ok(out);
        }
        for entry in std::fs::read_dir(&self.dir)? {
            let name = entry?.file_name().to_string_lossy().to_string();
            if let Some(d) = name.strip_suffix(".md") {
                if NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok() {
                    out.push(d.to_string());
                }
            }
        }
        out.sort();
        Ok(out)
    }

    fn write(&self, day: &Day) -> AppResult<()> {
        std::fs::create_dir_all(&self.dir)?;
        write_if_changed(&self.file_for(&day.date), &render(day))
    }
}

pub(crate) fn write_if_changed(path: &Path, content: &str) -> AppResult<()> {
    if std::fs::read_to_string(path).ok().as_deref() == Some(content) {
        return Ok(());
    }
    let tmp = path.with_extension("md.tmp");
    std::fs::write(&tmp, content)?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

fn check_date(date: &str) -> AppResult<()> {
    NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map(|_| ())
        .map_err(|_| AppError::Invalid(format!("not a date: {date}")))
}

fn clean_text(text: &str) -> AppResult<String> {
    // A task is one line; the checklist format can't hold more.
    let t = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() {
        return Err(AppError::Invalid("A task needs some text".into()));
    }
    Ok(t.replace("<!--", "<!−−"))
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..6].to_string()
}

pub fn parse(date: &str, text: &str) -> (Day, bool) {
    let mut day = Day {
        date: date.into(),
        ..Default::default()
    };
    let mut notes = Vec::new();
    let mut needed_ids = false;
    let mut seen_title = false;
    for line in text.lines() {
        if let Some(task) = parse_task_line(line) {
            let mut task = task;
            if task.id.is_empty() || day.tasks.iter().any(|t| t.id == task.id) {
                task.id = new_id();
                needed_ids = true;
            }
            day.tasks.push(task);
        } else if !seen_title && line.starts_with("# ") {
            seen_title = true;
        } else {
            notes.push(line);
        }
    }
    day.notes = notes.join("\n").trim().to_string();
    (day, needed_ids)
}

fn parse_task_line(line: &str) -> Option<Task> {
    let l = line.trim_start();
    let rest = l.strip_prefix("- [").or_else(|| l.strip_prefix("* ["))?;
    let mut chars = rest.chars();
    let mark = chars.next()?;
    let rest = chars
        .as_str()
        .strip_prefix("] ")
        .or_else(|| (chars.as_str() == "]").then_some(""))?;
    let done = match mark {
        ' ' => false,
        'x' | 'X' => true,
        _ => return None,
    };
    let (body, meta) = match (rest.rfind("<!--"), rest.trim_end().ends_with("-->")) {
        (Some(i), true) => {
            let m = rest[i + 4..].trim_end();
            (&rest[..i], &m[..m.len() - 3])
        }
        _ => (rest, ""),
    };
    let mut task = Task {
        id: String::new(),
        text: body.trim().to_string(),
        done,
        repo: None,
        carried_from: None,
    };
    for kv in meta.split_whitespace() {
        match kv.split_once(':') {
            Some(("id", v)) => task.id = v.to_string(),
            Some(("repo", v)) => task.repo = Some(v.to_string()),
            Some(("carried", v)) => task.carried_from = Some(v.to_string()),
            _ => {}
        }
    }
    if task.text.is_empty() {
        return None;
    }
    Some(task)
}

pub fn render(day: &Day) -> String {
    let title = NaiveDate::parse_from_str(&day.date, "%Y-%m-%d")
        .map(|d| d.format("%A %-d %B %Y").to_string())
        .unwrap_or_else(|_| day.date.clone());
    let mut out = format!("# Tasks for {title}\n\n");
    for t in &day.tasks {
        out.push_str(if t.done { "- [x] " } else { "- [ ] " });
        out.push_str(&t.text);
        out.push_str(" <!-- id:");
        out.push_str(&t.id);
        if let Some(r) = &t.repo {
            out.push_str(" repo:");
            out.push_str(r);
        }
        if let Some(c) = &t.carried_from {
            out.push_str(" carried:");
            out.push_str(c);
        }
        out.push_str(" -->\n");
    }
    if !day.notes.trim().is_empty() {
        out.push('\n');
        out.push_str(day.notes.trim());
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_what_people_and_agents_write() {
        let text = "# Tasks for today\n\n- [ ] plain task\n* [x] Done one <!-- id:abc123 repo:api -->\n- [X] shouted\nsome notes\n- not a task\n";
        let (day, needed) = parse("2026-12-11", text);
        assert!(needed);
        assert_eq!(day.tasks.len(), 3);
        assert_eq!(day.tasks[0].text, "plain task");
        assert!(!day.tasks[0].done);
        assert_eq!(day.tasks[1].id, "abc123");
        assert_eq!(day.tasks[1].repo.as_deref(), Some("api"));
        assert!(day.tasks[2].done);
        assert_eq!(day.notes, "some notes\n- not a task");
        // And it survives a round trip.
        let (again, needed) = parse("2026-12-11", &render(&day));
        assert!(!needed);
        assert_eq!(again.tasks, day.tasks);
        assert_eq!(again.notes, day.notes);
    }

    #[test]
    fn duplicate_ids_are_replaced() {
        let (day, needed) = parse(
            "2026-12-11",
            "- [ ] a <!-- id:x -->\n- [ ] b <!-- id:x -->\n",
        );
        assert!(needed);
        assert_ne!(day.tasks[0].id, day.tasks[1].id);
    }

    #[test]
    fn rolls_unfinished_tasks_forward() {
        let dir = tempfile::tempdir().unwrap();
        let t = Tasks::new(dir.path().to_path_buf());
        let a = t.add("2026-12-09", "old open", None).unwrap();
        let b = t.add("2026-12-09", "old done", None).unwrap();
        t.update(
            "2026-12-09",
            &b.id,
            TaskPatch {
                done: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        t.add("2026-12-10", "yesterday open", Some("api".into()))
            .unwrap();
        t.add("2026-12-11", "today's own", None).unwrap();

        assert_eq!(t.roll_over("2026-12-11").unwrap(), 2);
        let today = t.day("2026-12-11").unwrap();
        let texts: Vec<_> = today.tasks.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(texts, ["old open", "yesterday open", "today's own"]);
        assert_eq!(today.tasks[0].id, a.id);
        assert_eq!(today.tasks[0].carried_from.as_deref(), Some("2026-12-09"));
        assert_eq!(today.tasks[1].repo.as_deref(), Some("api"));
        // Finished tasks stay in history; emptied days disappear.
        assert_eq!(t.day("2026-12-09").unwrap().tasks.len(), 1);
        assert!(!t.file_for("2026-12-10").exists());
        // Idempotent, and a carried task keeps its original date when carried again.
        assert_eq!(t.roll_over("2026-12-11").unwrap(), 0);
        assert_eq!(t.roll_over("2026-12-12").unwrap(), 3);
        assert_eq!(
            t.day("2026-12-12").unwrap().tasks[0]
                .carried_from
                .as_deref(),
            Some("2026-12-09")
        );
    }

    #[test]
    fn multi_line_text_is_flattened() {
        let dir = tempfile::tempdir().unwrap();
        let t = Tasks::new(dir.path().to_path_buf());
        let task = t
            .add("2026-12-11", "  two\nlines <!-- id:evil -->", None)
            .unwrap();
        let day = t.day("2026-12-11").unwrap();
        assert_eq!(day.tasks, vec![task]);
    }
}
