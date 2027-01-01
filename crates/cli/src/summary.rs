//! The short text of a run (Note PT): problems counted by code from the events, and the lists of what was not made from
//! the run's result. No file that failed or was left out is missing from both its list and the list's `and N more`.
use crate::human::{done_line, shown, skip_line, words, Words};
use engine::also::{SetNote, NOT_WRITTEN, NO_PBR_SETS, SKIPPED_SET};
use engine::api::{progress_every, progress_point, progress_written, BatchSummary};
use engine::codes::{Code, Severity, Warning};
use engine::discover::{InputFile, InputKind};
use engine::events::{EngineEvent, EventKind, EventSink, SkipKind};
use engine::overrides::project_rel;
use engine::pack::plan::{key_stem, name_path};
use engine::policy::ResolvedJob;
use engine::sets::set_id;
use engine::unmade::{cancelled_files, Unmade, Why};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The most files one list shows.
pub const LIST_MAX: usize = 20;
/// The last line of a run's text.
pub const MORE: &str = "Add --verbose for a line per file, or --json for every event.\n";
/// The title of the folder entries discovery could not read.
const UNREADABLE: &str = "Could not be read";
/// The most names one problem shows.
const EXAMPLES: usize = 3;
/// How often a run says that it still works.
pub const PROGRESS_EVERY: Duration = Duration::from_secs(30);

/// How a run ended.
pub struct Outcome<'a> {
    /// `None`: an engine error stopped the run, so there is no totals line.
    pub sum: Option<&'a BatchSummary>,
    pub unmade: &'a [Unmade],
    /// `-o`: outputs are shown below it.
    pub out: &'a Path,
    /// The request's `output_root`, one per Also folder: set ids are cut below it.
    pub roots: &'a [PathBuf],
    /// The folder `[files]` keys are relative to.
    pub project: Option<&'a Path>,
    pub dry_run: bool,
    pub validated: bool,
    /// What the Vanilla or CM folder of an Also export lacks by set: a note per folder, one for both when the set was left
    /// out before them.
    pub sets: &'a [SetNote],
    /// `AlsoSummary::copied`: in no `converted` count.
    pub copied: u32,
    /// How a cancel or an error stopped an Also export, in whole sentences.
    pub stopped: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Label {
    File,
    Set,
    /// The problem names neither: its message stands in.
    Message,
}

struct Example {
    label: Label,
    /// Whole, as the event has it.
    name: String,
    /// The path the `[files]` key the advice is about names, where that is not the file's own.
    key: Option<PathBuf>,
    message: Option<String>,
}

#[derive(Default)]
struct Problem {
    count: usize,
    examples: Vec<Example>,
}

#[derive(Default)]
struct Counts {
    /// The first batch and its files. An Also export's later folders are batches of their own, over the same sets.
    batch: Option<(String, usize)>,
    shaders: BTreeMap<Option<engine::shader::SetShader>, (usize, Option<String>)>,
    problems: BTreeMap<(Severity, Code), Problem>,
    /// A planned job (`EngineEvent::job`) and the path its `key_stem` gives: the warnings that follow name only its input.
    planned: Option<(String, PathBuf)>,
    /// Whether any job is planned: the plan sends them all at its end.
    any_planned: bool,
    example: Option<String>,
    /// The DDS files `inspect` has read, and all of them.
    dds: Option<(usize, usize)>,
    /// The files `inspect` or `export` plans, for a plan whose events do not come here.
    planning: Option<usize>,
    /// Outputs written or found up to date.
    done: usize,
}

/// The file glob matches the name the engine planned, including any input alias.
/// Starting the word with file: lets PowerShell concatenate quoted pieces as Bash does.
fn set_example(job: &ResolvedJob) -> Option<String> {
    use engine::config::AlphaPolicy;
    use engine::policy::{availability, Availability, JobStatus, Need};
    let JobStatus::Unresolved { needs, .. } = &job.status else {
        return None;
    };
    let (field, value) = if needs.contains(&Need::Subtype) {
        let ty = job
            .suggestions
            .iter()
            .find(|s| availability(job.profile.target, s.subtype) == Availability::Available)?;
        ("subtype", ty.subtype.id())
    } else if needs.contains(&Need::AlphaMeaning) {
        let policy = match job.offer.alpha? {
            AlphaPolicy::Blend => "blend",
            AlphaPolicy::Cutout => "cutout",
            _ => return None,
        };
        ("alpha.policy", policy)
    } else {
        return None;
    };
    Some(format!(
        "Example:\n    {}",
        engine::overrides::file_setting(&job.game_path, field, value)
    ))
}

impl Counts {
    /// Builds nothing once the problems of `job` have their names.
    fn plan(&mut self, ev: &EngineEvent, job: &ResolvedJob) {
        self.any_planned = true;
        if self.example.is_none() {
            self.example = set_example(job);
        }
        let open = |w: &Warning| {
            let p = self.problems.get(&(w.severity, w.code));
            p.is_none_or(|p| p.examples.len() < EXAMPLES)
        };
        if (job.warnings.iter()).any(|w| shown(w) && open(w) && advises_config(w)) {
            let path = key_stem(job).map(|s| name_path(job).with_file_name(s));
            self.planned = ev.job.clone().zip(path);
        }
    }

    fn problem(&mut self, ev: &EngineEvent, w: &Warning) {
        let p = self.problems.entry((w.severity, w.code)).or_default();
        p.count += 1;
        if w.code == Code::CfgSkipped {
            // Each is a place in the user's file, so all are shown, two with the same text too (Note PV).
            p.examples.push(Example {
                label: Label::Message,
                name: w.message.clone(),
                key: None,
                message: None,
            });
            return;
        }
        if p.examples.len() == EXAMPLES {
            return;
        }
        let named = |s: &'_ Option<String>| s.as_deref().is_some_and(|s| !s.is_empty());
        let (label, name) = if named(&ev.path) {
            (Label::File, ev.path.as_deref().unwrap_or_default())
        } else if named(&ev.set) {
            (Label::Set, ev.set.as_deref().unwrap_or_default())
        } else {
            (Label::Message, w.message.as_str())
        };
        let key = (self.planned.as_ref())
            .filter(|(job, _)| ev.job.as_ref() == Some(job) && advises_config(w))
            .map(|(_, path)| path);
        let same = |e: &Example| e.label == label && e.name == name && e.key.as_ref() == key;
        if p.examples.iter().any(same) {
            return;
        }
        // A batch-wide anti_ringing notice can precede the first file's coverage_target reason.
        let first_ignored_file = w.code == Code::CfgKeyIgnored
            && label == Label::File
            && !p.examples.iter().any(|e| e.label == Label::File);
        let says = label != Label::Message
            && (p.examples.is_empty() || w.severity == Severity::Error || first_ignored_file);
        p.examples.push(Example {
            label,
            name: name.to_string(),
            key: key.cloned(),
            message: says.then(|| w.message.clone()),
        });
    }
}

pub struct Summary {
    inputs: Vec<PathBuf>,
    recursive: bool,
    words: Words,
    export: bool,
    counts: Mutex<Counts>,
}

/// Runs under the lock every worker waits on (`Reporter::emit_job`), several times per file: it counts, and builds text
/// only for what it keeps.
impl EventSink for Summary {
    fn emit(&self, ev: &EngineEvent) {
        match &ev.kind {
            EventKind::BatchStarted { inputs, .. } => {
                let mut c = self.counts();
                if c.batch.is_none() {
                    c.batch = Some((ev.batch.clone(), *inputs));
                }
                drop(c);
                progress_point();
            }
            // `convert` prints these from `Plan::unmatched_keys`: the event also names the key of an output that failed
            // to plan.
            EventKind::Warning(w) if w.code == Code::CfgFileUnmatched => {}
            EventKind::Warning(w) if shown(w) => self.counts().problem(ev, w),
            EventKind::SetResolved {
                shader,
                shader_name,
                warnings,
                ..
            } => {
                let mut c = self.counts();
                if c.batch.as_ref().is_some_and(|(id, _)| *id == ev.batch) {
                    let count = c
                        .shaders
                        .entry(shader.as_ref().map(|p| p.shader.clone()))
                        .or_insert_with(|| (0, shader_name.clone()));
                    count.0 += 1;
                }
                for w in warnings.iter().filter(|w| w.severity >= Severity::Warning) {
                    c.problem(ev, w);
                }
            }
            // Its warnings are not counted here: each comes again as a `Warning`.
            EventKind::FilePlanned { job } => self.counts().plan(ev, job),
            EventKind::FileDone { .. }
            | EventKind::FileSkipped {
                kind: SkipKind::UpToDate,
                ..
            } => self.counts().done += 1,
            _ => {}
        }
    }
}

impl Summary {
    pub fn new(inputs: &[PathBuf], recursive: bool) -> Summary {
        Summary {
            inputs: inputs.to_vec(),
            recursive,
            words,
            export: false,
            counts: Mutex::default(),
        }
    }

    pub fn for_export(mut self, words: Words) -> Self {
        self.export = true;
        self.words = words;
        self
    }

    fn counts(&self) -> MutexGuard<'_, Counts> {
        self.counts.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `inspect` has read `done` of its `all` DDS files.
    pub fn reading_dds(&self, done: usize, all: usize) {
        self.counts().dds = Some((done, all));
        progress_point();
    }

    /// `inspect` has read its DDS files, or `export` has opened its project, and goes on to plan `files`.
    pub fn planning(&self, files: usize) {
        self.counts().planning = Some(files);
        progress_point();
    }

    /// The line of a run that takes long. Once files are planned it has no total: one can still have failed.
    pub fn progress(&self, elapsed: Duration) -> String {
        let (dds, files, any_planned, done) = {
            let c = self.counts();
            let files = c.batch.as_ref().map(|(_, n)| *n).or(c.planning);
            (c.dds, files, c.any_planned, c.done)
        };
        let at = match (files, dds) {
            (None, None) => "looking for files".to_string(),
            (None, Some((read, all))) => format!("reading DDS files, {read} of {all}"),
            (Some(n), _) if !any_planned => format!("planning {}", plural(n, "file")),
            (Some(_), _) => format!("{} done", plural(done, "file")),
        };
        format!("still working: {at}, {} s", elapsed.as_secs())
    }

    /// `inspect`'s text for inputs without an image: the entries that could not be read, or that there is nothing.
    pub fn without_images(&self, found_dds: bool, unreadable: Vec<String>) -> String {
        let mut l = Lists::cut_at(LIST_MAX);
        l.plain(UNREADABLE, texts(unreadable));
        if !found_dds && l.text.is_empty() {
            return format!("{}\n", self.nothing("inspect"));
        }
        l.text
    }

    /// A file below the input folder when there is one, the form `[files]` keys and `file:` globs take.
    pub fn file(&self, p: &Path) -> String {
        match self.inputs.as_slice() {
            [one] => below(one, p),
            _ => slashed(p),
        }
    }

    /// [`Self::file`], and the `[files]` key where it is another name: the config is outside the input folder, or `named`
    /// is the key's own.
    fn keyed(&self, p: &Path, named: Option<&Path>, end: &Outcome) -> String {
        let name = self.file(p);
        let file = InputFile {
            path: named.unwrap_or(p).to_path_buf(),
            rel: named.unwrap_or(p).to_path_buf(),
            game_path: String::new(),
            output: PathBuf::new(),
            kind: InputKind::Image,
            real_rel: None,
        };
        match end.project.and_then(|root| project_rel(root, &file)) {
            Some(key) if key != name => format!("{name} ([files] key: {key})"),
            _ => name,
        }
    }

    pub fn render(&self, end: &Outcome) -> String {
        self.render_with_outputs(end).0
    }

    /// The text, and each output a row of it shows.
    pub fn render_with_outputs<'a>(&self, end: &Outcome<'a>) -> (String, Vec<&'a Path>) {
        let c = self.counts();
        let Lists {
            text: lists,
            outputs,
            ..
        } = self.lists(end, LIST_MAX);
        if end.sum.is_none() && lists.is_empty() {
            return (lists, outputs);
        }
        let mut t = self.first_line(&c, end.unmade, self.export && end.project.is_none());
        t.push_str("\n\n");
        let problems = self.problems(&c, end);
        if !problems.is_empty() {
            t.push_str(&problems);
            t.push('\n');
        }
        t.push_str(&lists);
        let Some(s) = end.sum else {
            return (t, outputs);
        };
        let idle = s.converted + s.checked_failed + s.kept_older_encode + s.kept_lower_target == 0;
        let whole = end.stopped.is_none() && lists.is_empty() && s.not_written.is_empty();
        if !end.dry_run && s.up_to_date > 0 && idle && end.copied == 0 && whole {
            let line = (self.words)(None, "Nothing to do: every output is up to date.");
            let _ = writeln!(t, "{line}");
        }
        if end.copied > 0 {
            let _ = writeln!(
                t,
                "{}: {} from the PBR folder",
                if end.dry_run { "would copy" } else { "copied" },
                plural(end.copied as usize, "vanilla file")
            );
        }
        if let Some(why) = &end.stopped {
            let _ = writeln!(t, "{why}");
        }
        if end.dry_run {
            let _ = writeln!(
                t,
                "plan: {} ready, {} skipped ({} on purpose), {} failed, {} cancelled",
                s.ready,
                s.skipped,
                s.skipped_intentional,
                s.failed,
                s.cancelled.len()
            );
        } else {
            let done = done_line(end.validated, s, s.cancelled.len());
            let done = (self.words)(Some(Code::OutKeptOlderEncode), &done);
            let _ = writeln!(t, "{done}");
        }
        t.push_str(MORE);
        (t, outputs)
    }

    pub(super) fn input(&self) -> String {
        match self.inputs.as_slice() {
            [one] => one.display().to_string(),
            many => format!("{} inputs", many.len()),
        }
    }

    fn nothing(&self, verb: &str) -> String {
        let hint = if self.recursive {
            ""
        } else {
            " Add --recursive to read its subfolders."
        };
        let input = self.input();
        format!("Nothing to {verb}: no images or DDS files in {input}.{hint}")
    }

    fn first_line(&self, c: &Counts, unmade: &[Unmade], manual: bool) -> String {
        let input = self.input();
        let files = c.batch.as_ref().map_or(0, |(_, n)| *n);
        if files == 0 {
            if unmade.iter().any(|u| u.why == Why::Unreadable) {
                return format!("{input}: 0 files");
            }
            return self.nothing("convert");
        }
        if manual {
            return format!("{input}: {}", plural(files, "file"));
        }
        let mut shaders: Vec<_> = c
            .shaders
            .iter()
            .map(|(s, (n, name))| {
                (
                    s.as_ref().map_or("no shader", |s| s.id()),
                    *n,
                    name.as_deref(),
                )
            })
            .collect();
        shaders.sort_unstable_by_key(|&(id, n, _)| (std::cmp::Reverse(n), id));
        let sets = shaders.iter().map(|(_, n, _)| n).sum();
        let each: Vec<String> = shaders
            .iter()
            .map(|(s, n, name)| match name {
                Some(name) => format!("{n} {name} ({s})"),
                None => format!("{n} {s}"),
            })
            .collect();
        let each = if each.is_empty() {
            String::new()
        } else {
            format!(" ({})", each.join(", "))
        };
        format!(
            "{input}: {}, {}{each}",
            plural(files, "file"),
            plural(sets, "set")
        )
    }

    fn problems(&self, c: &Counts, end: &Outcome) -> String {
        let mut groups: Vec<_> = c.problems.iter().collect();
        groups.sort_by_key(|((severity, code), p)| {
            (
                std::cmp::Reverse(*severity),
                std::cmp::Reverse(p.count),
                code.as_str(),
            )
        });
        let mut t = String::new();
        for ((severity, code), p) in groups {
            let fix = if *code == Code::CfgKeyIgnored
                && p.examples.iter().any(|e| e.label == Label::File)
            {
                Cow::Borrowed("A setting has no effect on these textures - check where it applies")
            } else {
                fix_sentence(*code)
            };
            let words = |text| (self.words)(Some(*code), text);
            let _ = writeln!(
                t,
                "{} {} ({}): {}",
                severity_id(*severity),
                code.as_str(),
                p.count,
                words(&fix)
            );
            let keys = (p.examples.iter().filter_map(|e| e.message.as_deref()))
                .chain([raw_sentence(*code)])
                .any(names_config);
            let mut names: Vec<String> = vec![];
            for e in &p.examples {
                let name = match e.label {
                    Label::File if keys => self.keyed(Path::new(&e.name), e.key.as_deref(), end),
                    Label::File => self.file(Path::new(&e.name)),
                    Label::Set => set_name(
                        (end.roots.iter())
                            .map(|r| set_id(r, &e.name))
                            .find(|id| *id != e.name)
                            .unwrap_or_else(|| e.name.clone()),
                    ),
                    Label::Message => words(&e.name).into_owned(),
                };
                // Two Also folders can hold one set id.
                if e.label != Label::Message && names.contains(&name) {
                    continue;
                }
                let _ = match &e.message {
                    Some(m) => writeln!(t, "  {name}: {}", words(m)),
                    None => writeln!(t, "  {name}"),
                };
                names.push(name);
            }
            if !self.export && *severity == Severity::Blocking && *code == Code::SugLowConfidence {
                if let Some(line) = &c.example {
                    let _ = writeln!(t, "  {line}");
                }
            }
        }
        t
    }

    /// Every list with all its rows, for a text without the rest of the summary.
    pub fn every_row(&self, end: &Outcome) -> String {
        self.lists(end, usize::MAX).text
    }

    /// Every list, each with an empty line after it and at most `max` rows.
    fn lists<'a>(&self, end: &Outcome<'a>, max: usize) -> Lists<'a> {
        let mut l = Lists::cut_at(max);
        let sum = end.sum;
        let cancelled = sum.map_or(vec![], |s| cancelled_files(&s.cancelled, &s.cancelled_to));
        // A packed output cancelled before it was put together is a failed recipe to the engine too. A recipe that
        // failed for its own reason stays: the row of the same output is a file already packed.
        let not_run = (end.unmade.iter()).filter(|u| u.why == Why::NotRun && u.is_cancelled());
        let stopped: HashSet<&Path> = (cancelled.iter().filter_map(|(_, output)| *output))
            .chain(not_run.filter_map(|u| u.output.as_deref()))
            .collect();
        let twice = |u: &Unmade| {
            u.why == Why::Recipe
                && u.is_cancelled()
                && u.output.as_deref().is_some_and(|o| stopped.contains(o))
        };
        for (why, title) in [
            (Why::Unreadable, UNREADABLE),
            (Why::Failed, "Failed"),
            (Why::Recipe, "Packed maps not made"),
            (Why::NotConverted, "Not converted"),
            (Why::LeftOut, "Left out"),
            (Why::NotRun, "Not run"),
        ] {
            let of = (end.unmade.iter()).filter(|u| u.why == why && !twice(u));
            match why {
                Why::Unreadable => l.plain(title, texts(of.map(|u| u.reason.clone()))),
                Why::NotRun => l.plain(title, of.map(|u| self.entry(u, end)).collect()),
                _ => self.reasons_list(&mut l, title, of, end),
            }
        }
        let made_from = |input: &Path, output: &'a Path| -> Row<'a> {
            let text = format!("{} -> {}", self.file(input), below(end.out, output));
            (text, Some(output))
        };
        let invalid = sum.map_or(&[][..], |s| &s.invalid);
        let invalid = invalid.iter().map(|(i, o)| made_from(i, o)).collect();
        l.plain("Failed validation", invalid);
        let cancelled = cancelled.iter().map(|(input, output)| match output {
            Some(o) => made_from(input, o),
            None => (self.file(input), None),
        });
        l.plain("Cancelled", cancelled.collect());
        let (skipped, lost): (Vec<_>, Vec<_>) = end.sets.iter().partition(|n| n.why == SKIPPED_SET);
        for (title, notes) in [
            ("Sets not made for Vanilla or CM", lost),
            ("Sets left out of Vanilla and CM on purpose", skipped),
        ] {
            let rows = notes
                .iter()
                .map(|n| format!("{}: {}", set_name(n.id.clone()), n.why));
            l.plain(title, texts(rows));
        }
        l
    }

    fn entry<'a>(&self, u: &'a Unmade, end: &Outcome) -> Row<'a> {
        let input = u.input.as_deref();
        // The default name of an output that waits for a decision adds nothing.
        let output = u.output.as_deref().filter(|o| {
            u.why != Why::NotConverted || input.is_none_or(|i| i.file_stem() != o.file_stem())
        });
        let keys = names_config(&u.reason) || u.code.is_some_and(|c| names_config(raw_sentence(c)));
        let input = input.map(|i| {
            if keys {
                self.keyed(i, None, end)
            } else {
                self.file(i)
            }
        });
        let text = match (input, output.map(|o| below(end.out, o))) {
            (Some(i), Some(o)) => format!("{i} -> {o}"),
            (Some(name), None) | (None, Some(name)) => name,
            (None, None) => u.reason.clone(),
        };
        (text, output)
    }

    fn reasons_list<'a>(
        &self,
        l: &mut Lists<'a>,
        title: &str,
        of: impl Iterator<Item = &'a Unmade>,
        end: &Outcome,
    ) {
        let mut at: HashMap<(Option<Code>, &str), usize> = HashMap::new();
        let mut reasons: Vec<(String, Vec<Row>)> = vec![];
        for u in of {
            let i = *at.entry((u.code, &u.reason)).or_insert_with(|| {
                let reason = (self.words)(u.code, &u.reason);
                reasons.push((skip_line(u.code, &reason), vec![]));
                reasons.len() - 1
            });
            reasons[i].1.push(self.entry(u, end));
        }
        let sizes: Vec<usize> = reasons.iter().map(|(_, files)| files.len()).collect();
        let total: usize = sizes.iter().sum();
        if total == 0 {
            return;
        }
        let t = &mut l.text;
        let _ = writeln!(t, "{title} ({total}):");
        let mut dealt: Vec<_> = reasons.iter_mut().zip(deal(&sizes, l.max)).collect();
        for ((_, files), _) in &mut dealt {
            files.sort();
        }
        dealt.sort_by(|((_, a), _), ((_, b), _)| a.first().cmp(&b.first()));
        for ((reason, files), shown) in dealt {
            l.outputs
                .extend(files[..shown].iter().filter_map(|(_, output)| *output));
            if let [(file, _)] = files.as_slice() {
                let _ = writeln!(t, "  {file}: {reason}");
                continue;
            }
            let _ = writeln!(t, "  {reason}");
            for (file, _) in &files[..shown] {
                let _ = writeln!(t, "    {file}");
            }
            if files.len() > shown {
                let _ = writeln!(t, "    and {} more", files.len() - shown);
            }
        }
        let past: usize = sizes.iter().skip(l.max).sum();
        if past > 0 {
            let _ = writeln!(t, "  and {past} more");
        }
        t.push('\n');
    }
}

/// Nothing without a file, else the block with an empty line after it.
pub fn dds_files_text(files: &engine::dds_report::DdsFiles, max: usize) -> String {
    if files.count == 0 {
        return String::new();
    }
    let bad: Vec<String> = [
        (files.unreadable, "unreadable"),
        (files.issues, "with header issues"),
    ]
    .iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, what)| format!("{n} {what}"))
    .collect();
    let mut t = format!("DDS files: {}", files.count);
    if !bad.is_empty() {
        let _ = write!(t, " ({})", bad.join(", "));
    }
    t.push('\n');
    for line in capped(files.rows.iter().cloned(), max) {
        let _ = writeln!(t, "  {line}");
    }
    t.push('\n');
    t
}

/// Says every so often that a run still works, from a thread of its own: planning sends no events for minutes (Note PT).
/// The thread is never joined, because it sleeps. It looks at the flag and writes under one lock, so that no line follows
/// the final text, which is printed while [`Progress::finish`]'s guard is held.
pub struct Progress(Arc<Mutex<bool>>);

impl Progress {
    /// The progress of `s`, on stderr.
    pub fn watch(s: &Arc<Summary>) -> Progress {
        let (s, began) = (s.clone(), Instant::now());
        let line = move || s.progress(began.elapsed());
        Progress::start(progress_every(PROGRESS_EVERY), line, std::io::stderr())
    }

    pub fn start(
        every: Duration,
        line: impl Fn() -> String + Send + 'static,
        out: impl Write + Send + 'static,
    ) -> Progress {
        Progress::spawn(every, line, out, || {})
    }

    /// `before_lock` runs right before the thread takes the lock: a pause, in the test.
    fn spawn(
        every: Duration,
        line: impl Fn() -> String + Send + 'static,
        mut out: impl Write + Send + 'static,
        before_lock: impl Fn() + Send + 'static,
    ) -> Progress {
        let stopped = Arc::new(Mutex::new(false));
        let flag = stopped.clone();
        // Without the thread the lines are simply not printed.
        let _ = std::thread::Builder::new()
            .name("sdc-progress".into())
            .spawn(move || loop {
                std::thread::sleep(every);
                let line = format!("{}\n", line());
                before_lock();
                let stopped = flag.lock().unwrap_or_else(|e| e.into_inner());
                if *stopped {
                    return;
                }
                // A closed stderr is not a crash.
                let _ = out.write_all(line.as_bytes());
                progress_written();
            });
        Progress(stopped)
    }

    /// Stops the lines. Print the final text while holding the guard. A second call while it is held never returns.
    pub fn finish(&self) -> MutexGuard<'_, bool> {
        let mut stopped = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *stopped = true;
        stopped
    }
}

/// For the ways out by `?`: the error is printed after them.
impl Drop for Progress {
    fn drop(&mut self) {
        drop(self.finish());
    }
}

/// How many files each of the first `max` reasons shows: dealt out one at a time, so none hides another.
fn deal(sizes: &[usize], max: usize) -> Vec<usize> {
    let mut shown = vec![0; sizes.len().min(max)];
    let mut left = max.min(sizes.iter().sum());
    while left > 0 {
        for (n, size) in shown.iter_mut().zip(sizes) {
            if left > 0 && *n < *size {
                *n += 1;
                left -= 1;
            }
        }
    }
    shown
}

pub fn plural(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// A row's text, and the output it shows.
type Row<'a> = (String, Option<&'a Path>);

fn texts<'a>(rows: impl IntoIterator<Item = String>) -> Vec<Row<'a>> {
    rows.into_iter().map(|text| (text, None)).collect()
}

struct Lists<'a> {
    /// The most rows of one list.
    max: usize,
    text: String,
    /// The outputs of the rows in `text`: none of a row that `and N more` stands for.
    outputs: Vec<&'a Path>,
}

impl<'a> Lists<'a> {
    fn cut_at(max: usize) -> Self {
        Lists {
            max,
            text: String::new(),
            outputs: vec![],
        }
    }

    fn plain(&mut self, title: &str, mut rows: Vec<Row<'a>>) {
        if rows.is_empty() {
            return;
        }
        rows.sort();
        let shown = rows.iter().take(self.max);
        self.outputs.extend(shown.filter_map(|(_, output)| *output));
        let _ = writeln!(self.text, "{title} ({}):", rows.len());
        for line in capped(rows.into_iter().map(|(text, _)| text), self.max) {
            let _ = writeln!(self.text, "  {line}");
        }
        self.text.push('\n');
    }
}

/// `lines`, at most `max`, then `and N more`.
fn capped(mut lines: impl ExactSizeIterator<Item = String>, max: usize) -> Vec<String> {
    let mut v: Vec<String> = lines.by_ref().take(max).collect();
    if lines.len() > 0 {
        v.push(format!("and {} more", lines.len()));
    }
    v
}

/// The `notes` of an Also export for the short text: first the ones about the export or a whole folder, all of them, then
/// the kept files that are none of `printed`, the outputs the run's text shows, [`capped`].
pub fn short_notes(notes: &[String], printed: &[&Path], out: &Path) -> Vec<String> {
    let listed: HashSet<String> = (printed.iter())
        .map(|p| below(out, p).to_lowercase())
        .collect();
    let file = |n: &String| {
        Some(
            n.strip_suffix(NOT_WRITTEN)?
                .strip_suffix(": ")?
                .to_lowercase(),
        )
    };
    let (files, other): (Vec<_>, Vec<_>) = notes.iter().partition(|n| n.ends_with(NOT_WRITTEN));
    let files: Vec<String> = (files.into_iter())
        .filter(|n| !file(n).is_some_and(|f| listed.contains(&f)))
        .cloned()
        .collect();
    // The engine's text says that the project has no PBR set and that Vanilla holds copies only. Neither has to be so.
    let other = other.into_iter().map(|n| match n.as_str() {
        NO_PBR_SETS => "no PBR sets to derive; no CM folder written".into(),
        _ => n.clone(),
    });
    other.chain(capped(files.into_iter(), LIST_MAX)).collect()
}

/// A set's id as `--set set:<id>` takes it for that set alone: an id without a `/` also names each set whose id ends in
/// it.
pub fn set_name(id: String) -> String {
    if id.contains('/') {
        id
    } else {
        format!("/{id}")
    }
}

fn advises_config(w: &Warning) -> bool {
    names_config(&w.message) || names_config(raw_sentence(w.code))
}

/// Whether advice sends the reader to `sdc.toml`, where a file is named by its key.
fn names_config(advice: &str) -> bool {
    advice.contains("[files]") || advice.contains("sdc.toml")
}

fn slashed(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// `p` below `root`, or whole when it is `root` or not under it.
pub fn below(root: &Path, p: &Path) -> String {
    match p.strip_prefix(root) {
        Ok(rest) if !rest.as_os_str().is_empty() => slashed(rest),
        _ => slashed(p),
    }
}

fn severity_id(s: Severity) -> &'static str {
    match s {
        Severity::Info => "info",
        Severity::Warning => "warning",
        Severity::Blocking => "blocking",
        Severity::Error => "error",
    }
}

/// What to do about `code`, for someone at a command line, in plain dashes.
pub fn fix_sentence(code: Code) -> Cow<'static, str> {
    let s = raw_sentence(code);
    if s.contains('\u{2014}') {
        Cow::Owned(s.replace('\u{2014}', "-"))
    } else {
        Cow::Borrowed(s)
    }
}

/// `Code::sentence`, but for the ones that name a control of the GUI and the Info codes it has none for. Builds nothing,
/// for `emit`.
fn raw_sentence(code: Code) -> &'static str {
    use Code::*;
    match code {
        SugLowConfidence => "Set subtype or alpha.policy in sdc.toml or with --set; --accept-suggestions high takes the sure suggestions",
        LossAlphaData => "Check alpha.policy and choose a format that keeps the alpha channel",
        CfgInvalid => "A setting has a value that isn't allowed - fix it in sdc.toml or --set",
        CfgFileUnmatched => "A [files] entry matches no file - fix its path or remove it",
        SetEditStale => "A set id matches no set - use the set's path below the input folder, such as textures/armor/iron",
        InAliasStale => "An [inputs] entry matches no file - fix its path or remove it",
        InAliasInvalid => "An [inputs] alias was refused - fix its \"as\" path",
        OutUnknownExisting => "A file Tessalith has no record of writing was kept - see \"Not written\" below",
        OutChangedExisting => "Tessalith could not confirm the existing file was unchanged - see \"Not written\" below",
        ChanNormalLength => "This normal map's blue (Z) channel doesn't match its red and green - set channels.reconstruct_z = true for it, or replace the file",
        FmtLandscapeBc1 => "Landscape BC1 can't keep the alpha - set alpha.policy = \"remove\", or use BC7 or BC3",
        DimFlowSmall => "This flow map is small - use a bigger image, or leave it",
        PackAlphaReplaced => "The flow map replaces the specular mask in this normal map's alpha - remove helper.role from the flow to keep the mask, or leave it",
        AlsoPhaseFailed => "An extra export step stopped with an error - fix the cause named here and run again",
        FmtTargetReplaced => "The target substituted a format it supports",
        FmtBc3AsBc1 => "BC3 with its alpha removed is stored as BC1 - nothing to do",
        CfgFilterIgnored => "The mip filter can't be used on this texture, so it uses box - nothing to do",
        CfgFilterRange => "Kaiser can't be used on values above 1, so this texture uses tent - nothing to do",
        CfgInheritDropped => "A setting can't be used for this output, so it was left out - nothing to do",
        CfgKeyIgnored => "This key has no effect - delete it",
        RdoNoLevel => "encoder.rdo has no effect on some textures - nothing to do",
        c => c.sentence(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::events::Stage;
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;

    thread_local! {
        static CALLS: Cell<u64> = const { Cell::new(0) };
    }

    /// Counts this thread's allocation calls, as `engine/tests/alloc_budget.rs` does.
    struct Counting;
    /// `try_with`: a thread that is starting or ending has no counter, and the allocator must not panic there.
    fn add() {
        let _ = CALLS.try_with(|c| c.set(c.get() + 1));
    }
    // SAFETY: forwards every call to the system allocator; only adds to a per-thread counter.
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            add();
            // SAFETY: the caller's layout contract passes straight through to `System`.
            unsafe { System.alloc(l) }
        }
        unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
            // SAFETY: `p` and `l` come from this allocator, which only forwards to `System`.
            unsafe { System.dealloc(p, l) }
        }
        unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
            add();
            // SAFETY: `p`, `l` and `n` come from this allocator's caller and pass straight through to `System`.
            unsafe { System.realloc(p, l, n) }
        }
    }
    #[global_allocator]
    static COUNTING: Counting = Counting;

    fn new() -> Summary {
        Summary::new(&["in".into()], true)
    }

    fn event(path: Option<&str>, set: Option<&str>, kind: EventKind) -> EngineEvent {
        EngineEvent {
            schema: 2,
            seq: 0,
            ts: String::new(),
            batch: "b".into(),
            set: set.map(str::to_string),
            path: path.map(str::to_string),
            job: None,
            kind,
        }
    }

    fn started() -> EngineEvent {
        let kind = EventKind::BatchStarted {
            target: engine::config::Target::Cs.into(),
            target_name: None,
            preset: "cs-quality".into(),
            inputs: 9,
        };
        event(None, None, kind)
    }

    fn warning(code: Code, message: &str) -> EventKind {
        EventKind::Warning(Warning::new(code, message))
    }

    fn unmade(why: Why, input: &str, output: &str, reason: &str) -> Unmade {
        Unmade {
            why,
            input: Some(format!("in/{input}").into()),
            output: Some(format!("out/{output}").into()),
            code: None,
            reason: reason.into(),
        }
    }

    fn failed(name: &str, reason: &str) -> Unmade {
        let (input, output) = (format!("{name}.png"), format!("{name}.dds"));
        unmade(Why::Failed, &input, &output, reason)
    }

    /// The text of a run that ended with `sum` and `unmade`.
    fn text(s: &Summary, sum: &BatchSummary, unmade: &[Unmade]) -> String {
        s.render(&Outcome {
            sum: Some(sum),
            unmade,
            out: Path::new("out"),
            roots: &["out".into()],
            project: None,
            dry_run: false,
            validated: false,
            sets: &[],
            copied: 0,
            stopped: None,
        })
    }

    fn list(unmade: &[Unmade]) -> String {
        text(&new(), &BatchSummary::default(), unmade)
    }

    /// The files of a list by its own count: its rows and every `and N more`.
    fn accounted(t: &str, title: &str) -> usize {
        let body = t.split_once(&format!("{title} (")).unwrap().1;
        let body = body.split_once("\n\n").unwrap().0;
        let rows = body.lines().skip(1).map(str::trim);
        rows.map(
            |l| match l.strip_prefix("and ").and_then(|l| l.strip_suffix(" more")) {
                Some(n) => n.parse().unwrap(),
                None => usize::from(l.contains(" -> ")),
            },
        )
        .sum()
    }

    /// Two hundred files of one reason must not hide one of another, and no slot stays empty.
    #[test]
    fn twenty_lines_are_shared_by_the_reasons() {
        let mut u: Vec<Unmade> = (0..200)
            .rev()
            .map(|i| failed(&format!("a{i:03}"), "Write: first"))
            .collect();
        u.push(failed("b", "Write: second"));
        let t = list(&u);
        assert!(
            t.contains("Failed (201):\n  Write: first\n    a000.png -> a000.dds\n"),
            "{t}"
        );
        assert!(
            t.contains(
                "    a018.png -> a018.dds\n    and 181 more\n  b.png -> b.dds: Write: second\n"
            ),
            "{t}"
        );
        assert_eq!(accounted(&t, "Failed"), 201, "{t}");
    }

    #[test]
    fn twenty_five_different_reasons_leave_none_uncounted() {
        let one: Vec<Unmade> = (0..25)
            .map(|i| failed(&format!("a{i:02}"), &format!("Write: error {i}")))
            .collect();
        let t = list(&one);
        assert!(
            t.contains("  a19.png -> a19.dds: Write: error 19\n  and 5 more\n\n"),
            "{t}"
        );
        assert_eq!(accounted(&t, "Failed"), 25, "{t}");
        // Two files each: one is shown of each of the first twenty, and the last five reasons are ten files.
        let more = (0..25).map(|i| failed(&format!("b{i:02}"), &format!("Write: error {i}")));
        let two: Vec<Unmade> = one.iter().cloned().chain(more).collect();
        let t = list(&two);
        assert!(
            t.contains(
                "  Write: error 19\n    a19.png -> a19.dds\n    and 1 more\n  and 10 more\n\n"
            ),
            "{t}"
        );
        assert_eq!(accounted(&t, "Failed"), 50, "{t}");
        // A list without reasons is capped too.
        let ready: Vec<Unmade> = (0..23)
            .map(|i| {
                unmade(
                    Why::NotRun,
                    &format!("{i:02}.png"),
                    &format!("{i:02}.dds"),
                    "",
                )
            })
            .collect();
        let t = list(&ready);
        assert!(t.contains("  19.png -> 19.dds\n  and 3 more\n\n"), "{t}");
        assert_eq!(accounted(&t, "Not run"), 23, "{t}");
    }

    /// A file already packed can have the output of a recipe too, so only a cancel of both is one event.
    #[test]
    fn only_a_cancelled_recipe_with_a_cancelled_output_is_left_out() {
        let lost = "source a_ao.png could not be read";
        for (why, stopped, listed) in [
            ("cancelled", "cancelled", false),
            ("cancelled", "not started", true),
            (lost, "cancelled", true),
            (lost, "not started", true),
        ] {
            let mut recipe = unmade(Why::Recipe, "", "a.dds", why);
            recipe.input = None;
            let t = list(&[
                recipe.clone(),
                unmade(Why::NotRun, "a.png", "a.dds", stopped),
            ]);
            assert_eq!(t.contains("Packed maps not made (1):"), listed, "{t}");
            assert_eq!(accounted(&t, "Not run"), 1, "{t}");
            let sum = BatchSummary {
                cancelled: vec!["in/a.png".into()],
                cancelled_to: vec![("in/a.png".into(), "out/a.dds".into())],
                ..Default::default()
            };
            let t = text(&new(), &sum, &[recipe]);
            assert_eq!(t.contains("Packed maps not made (1):"), why == lost, "{t}");
        }
    }

    /// A kept file whose row `and N more` stands for keeps its own note.
    #[test]
    fn only_the_outputs_of_shown_rows_are_given() {
        for why in [Why::NotRun, Why::Failed] {
            let rows: Vec<Unmade> = (0..23)
                .map(|i| unmade(why, &format!("{i:02}.png"), &format!("{i:02}.dds"), "no"))
                .collect();
            let (t, outputs) = new().render_with_outputs(&Outcome {
                sum: None,
                unmade: &rows,
                out: Path::new("out"),
                roots: &[],
                project: None,
                dry_run: false,
                validated: false,
                sets: &[],
                copied: 0,
                stopped: None,
            });
            assert!(t.contains("and 3 more\n"), "{t}");
            let want: Vec<PathBuf> = (0..20).map(|i| format!("out/{i:02}.dds").into()).collect();
            assert_eq!(outputs, want, "{why:?}");
        }
    }

    #[test]
    fn one_input_with_two_failed_outputs_is_listed_twice() {
        let u = ["a.dds", "a_m.dds"].map(|o| unmade(Why::Failed, "a.png", o, "Write: no"));
        let t = list(&u);
        assert!(
            t.contains("Failed (2):\n  Write: no\n    a.png -> a.dds\n    a.png -> a_m.dds\n"),
            "{t}"
        );
        // An output that waits is named only when its name is not the input's.
        let u = ["a.dds", "a_m.dds"].map(|o| unmade(Why::NotConverted, "a.png", o, "no type"));
        let t = list(&u);
        assert!(
            t.contains("Not converted (2):\n  no type\n    a.png\n    a.png -> a_m.dds\n"),
            "{t}"
        );
    }

    /// A set lost in the Vanilla and in the CM folder has two notes of one id.
    #[test]
    fn every_set_note_is_shown_or_counted() {
        let of = |id: usize, folder: &str| SetNote {
            id: format!("a/{id:02}"),
            why: format!("not derived: 1 map failed in the {folder} export"),
        };
        let mut sets: Vec<SetNote> = (0..12)
            .flat_map(|i| [of(i, "Vanilla"), of(i, "CM")])
            .collect();
        sets.push(SetNote {
            id: "iron".into(),
            why: SKIPPED_SET.into(),
        });
        let t = new().render(&Outcome {
            sum: Some(&BatchSummary::default()),
            unmade: &[],
            out: Path::new("out"),
            roots: &[],
            project: None,
            dry_run: false,
            validated: false,
            sets: &sets,
            copied: 0,
            stopped: None,
        });
        assert!(
            t.contains(
                "Sets not made for Vanilla or CM (24):\n  a/00: not derived: 1 map failed in the CM export\n  a/00: not derived: 1 map failed in the Vanilla export\n"
            ),
            "{t}"
        );
        assert!(t.contains(" in the Vanilla export\n  and 4 more\n\nSets left out of Vanilla and CM on purpose (1):\n  /iron: "), "{t}");
    }

    #[test]
    fn one_code_at_two_severities_is_two_groups() {
        let s = new();
        for severity in [Severity::Warning, Severity::Blocking, Severity::Warning] {
            let w = Warning {
                severity,
                ..Warning::new(Code::CfgUnavailable, "no")
            };
            s.emit(&event(Some("in/a.png"), None, EventKind::Warning(w)));
        }
        let t = text(&s, &BatchSummary::default(), &[]);
        let at = |line: &str| t.find(line).unwrap_or_else(|| panic!("{line}\n{t}"));
        assert!(
            at("blocking CFG-UNAVAILABLE (1): ") < at("warning CFG-UNAVAILABLE (2): "),
            "{t}"
        );
    }

    #[test]
    fn nothing_to_do_means_nothing() {
        let clean = BatchSummary {
            up_to_date: 3,
            ..Default::default()
        };
        let says = |s: &Summary, sum: &BatchSummary, u: &[Unmade]| {
            text(s, sum, u).contains("Nothing to do")
        };
        assert!(says(&new(), &clean, &[]));
        type Change = fn(&mut BatchSummary);
        let changes: [Change; 8] = [
            |s| s.invalid = vec![("in/a.png".into(), "out/a.dds".into())],
            |s| s.up_to_date = 0,
            |s| s.converted = 1,
            |s| s.checked_failed = 1,
            |s| s.kept_older_encode = 1,
            |s| s.kept_lower_target = 1,
            |s| s.cancelled = vec!["in/a.png".into()],
            |s| s.not_written = vec![crate::not_written::existing(Path::new("out/a.dds"))],
        ];
        for (i, change) in changes.iter().enumerate() {
            let mut sum = clean.clone();
            change(&mut sum);
            assert!(!says(&new(), &sum, &[]), "change {i}");
        }
        for why in [
            Why::Unreadable,
            Why::Failed,
            Why::Recipe,
            Why::NotConverted,
            Why::LeftOut,
            Why::NotRun,
        ] {
            let u = unmade(why, "a.png", "a.dds", "no");
            assert!(!says(&new(), &clean, &[u]), "{why:?}");
        }
    }

    /// A job from a real plan, with `codes` as its warnings.
    fn planned(codes: &[Code]) -> EventKind {
        let d = tempfile::tempdir().unwrap();
        image::RgbImage::new(8, 8)
            .save(d.path().join("a.png"))
            .unwrap();
        let req = engine::api::BatchRequest::new(
            vec![d.path().into()],
            d.path().join("out"),
            engine::config::Target::Cs,
        );
        let sink = Arc::new(engine::events::NullSink);
        let rep = engine::events::Reporter::new(sink, "b");
        let engine = engine::api::Engine::new().unwrap();
        let mut job = (engine.plan(req, &rep, &Default::default()).unwrap().jobs).remove(0);
        job.warnings = codes.iter().map(|c| Warning::new(*c, "m")).collect();
        EventKind::FilePlanned { job: job.into() }
    }

    /// Once a code has its three names, a further event costs no allocation, nor does one that is never shown.
    #[test]
    fn a_full_summary_allocates_nothing() {
        let s = new();
        // A code whose sentence has a dash the CLI replaces, that no summary shows; and one that is full.
        let job = planned(&[Code::DeriveNifSuggest, Code::CfgInvalid]);
        let of = |i: usize| {
            let (file, set) = (format!("in/{i}.png"), format!("out/{i}"));
            [
                event(Some(&file), Some(&set), warning(Code::PackDefaulted, "m")),
                event(Some(&file), Some(&set), warning(Code::CfgInvalid, "m")),
                event(None, Some(&set), warning(Code::ShaderMissingMap, "m")),
                event(None, None, warning(Code::CfgKeyIgnored, &file)),
                event(Some(&file), Some(&set), job.clone()),
                event(
                    Some(&file),
                    Some(&set),
                    EventKind::Progress {
                        stage: Stage::Mipmaps,
                        done: 1,
                        total: 9,
                    },
                ),
            ]
        };
        for i in 0..3 {
            of(i).iter().for_each(|e| s.emit(e));
        }
        let more: Vec<EngineEvent> = (3..1003).flat_map(of).collect();
        let before = CALLS.with(Cell::get);
        drop(std::hint::black_box(Box::new(0u8)));
        assert_eq!(CALLS.with(Cell::get) - before, 1, "the counter counts");
        let before = CALLS.with(Cell::get);
        more.iter().for_each(|e| s.emit(e));
        assert_eq!(CALLS.with(Cell::get) - before, 0);
        let t = text(&s, &BatchSummary::default(), &[]);
        assert!(t.contains("warning PACK-DEFAULTED (1003): "), "{t}");
    }

    #[test]
    fn an_error_shows_the_message_of_each_example() {
        let s = new();
        for code in [Code::CfgInvalid, Code::PackDefaulted] {
            for i in 0..4 {
                let (file, m) = (format!("in/{i}.png"), format!("message {i}"));
                s.emit(&event(Some(&file), None, warning(code, &m)));
            }
        }
        let t = text(&s, &BatchSummary::default(), &[]);
        assert!(
            t.contains("\n  0.png: message 0\n  1.png: message 1\n  2.png: message 2\nwarning PACK-DEFAULTED (4): "),
            "{t}"
        );
        assert!(
            t.contains("\n  0.png: message 0\n  1.png\n  2.png\n\n"),
            "{t}"
        );
    }

    #[test]
    fn a_setting_ignored_on_one_texture_can_apply_to_others() {
        let s = new();
        s.emit(&event(
            Some("leaf.png"),
            None,
            warning(
                Code::CfgKeyIgnored,
                "mips.coverage_target has no effect here",
            ),
        ));
        let t = text(&s, &BatchSummary::default(), &[]);
        assert!(
            t.contains("CFG-KEY-IGNORED") && !t.contains("delete it"),
            "{t}"
        );
    }

    #[test]
    fn ignored_batch_key_does_not_hide_the_first_file_reason() {
        let s = new();
        for (path, reason) in [
            (None, "mips.anti_ringing is ignored"),
            (Some("rock.png"), "mips.coverage_target has no effect"),
            (Some("wall.png"), "mips.coverage_target has no effect"),
        ] {
            s.emit(&event(path, None, warning(Code::CfgKeyIgnored, reason)));
        }
        let t = text(&s, &BatchSummary::default(), &[]);
        assert!(t.contains("mips.anti_ringing is ignored"), "{t}");
        assert!(
            t.contains("rock.png: mips.coverage_target has no effect"),
            "{t}"
        );
        assert_eq!(t.matches("mips.coverage_target").count(), 1, "{t}");
    }

    #[test]
    fn a_problem_without_a_file_shows_its_message() {
        let s = new();
        s.emit(&event(
            None,
            None,
            warning(Code::CfgKeyIgnored, "x is ignored"),
        ));
        let t = text(&s, &BatchSummary::default(), &[]);
        assert!(
            t.contains(
                "info CFG-KEY-IGNORED (1): This key has no effect - delete it\n  x is ignored\n\n"
            ),
            "{t}"
        );
    }

    #[test]
    fn one_set_named_twice_counts_twice_and_shows_once() {
        let s = new();
        s.emit(&started());
        let lacks = |m: &str| Warning::new(Code::ShaderMissingMap, m);
        let kind = EventKind::SetResolved {
            members: vec![],
            pbr: false,
            bake: false,
            recipes: vec![],
            shader: None,
            shader_name: None,
            warnings: vec![lacks("no normal"), lacks("no diffuse")],
        };
        s.emit(&event(None, Some("out/a/iron"), kind.clone()));
        // A later Also folder: its problems count, its sets do not.
        let later = EngineEvent {
            batch: "c".into(),
            ..event(None, Some("out2/a/iron"), kind)
        };
        s.emit(&later);
        let t = s.render(&Outcome {
            sum: Some(&BatchSummary::default()),
            unmade: &[],
            out: Path::new("."),
            roots: &["out".into(), "out2".into()],
            project: None,
            dry_run: false,
            validated: false,
            sets: &[],
            copied: 0,
            stopped: None,
        });
        assert!(t.starts_with("in: 9 files, 1 set (1 no shader)\n\n"), "{t}");
        assert!(t.contains("warning SHADER-MISSING-MAP (4): "), "{t}");
        assert!(t.contains("\n  a/iron: no normal\n\n"), "{t}");
    }

    #[test]
    fn every_shown_code_has_a_fix_sentence_for_the_command_line() {
        for &c in Code::ALL {
            if !shown(&Warning::new(c, "")) || c.as_str().starts_with("CHK-") {
                continue;
            }
            let f = fix_sentence(c);
            assert!(!f.is_empty() && f.is_ascii(), "{}: {f}", c.as_str());
            for gui in ["Rebuild Z", "Messages", "hover", "untick", "mark it"] {
                assert!(!f.contains(gui), "{}: {f}", c.as_str());
            }
        }
    }

    #[test]
    fn the_progress_line_names_the_stage() {
        let s = new();
        let at = |secs: u64| s.progress(Duration::from_millis(secs * 1000 + 900));
        assert_eq!(at(30), "still working: looking for files, 30 s");
        s.reading_dds(3, 14);
        assert_eq!(at(30), "still working: reading DDS files, 3 of 14, 30 s");
        s.planning(14);
        assert_eq!(at(30), "still working: planning 14 files, 30 s");
        let EventKind::BatchStarted { target, preset, .. } = started().kind else {
            unreachable!()
        };
        let kind = EventKind::BatchStarted {
            target,
            target_name: None,
            preset,
            inputs: 510,
        };
        s.emit(&event(None, None, kind));
        assert_eq!(at(60), "still working: planning 510 files, 60 s");
        for ev in planned_events() {
            s.emit(&ev);
        }
        let failed = EventKind::FileFailed {
            stage: Stage::Load,
            error: "no".into(),
        };
        s.emit(&event(Some("in/bad.png"), None, failed));
        let skipped = |kind| EventKind::FileSkipped {
            kind,
            code: None,
            reason: String::new(),
            check_passed: None,
            not_written: None,
        };
        s.emit(&event(
            Some("in/b.png"),
            None,
            skipped(SkipKind::Unresolved),
        ));
        assert_eq!(at(90), "still working: 0 files done, 90 s");
        s.emit(&event(Some("in/c.png"), None, skipped(SkipKind::UpToDate)));
        assert_eq!(at(90), "still working: 1 file done, 90 s");
        let kind = EventKind::FileDone {
            output: "out/d.dds".into(),
            validation: Default::default(),
            copied_from: None,
        };
        s.emit(&event(Some("in/d.png"), None, kind));
        assert_eq!(at(120), "still working: 2 files done, 120 s");
    }

    /// The `file_planned` events of a plan of one image.
    fn planned_events() -> Vec<EngineEvent> {
        use engine::api::{BatchRequest, CancelToken, Engine};
        let d = tempfile::tempdir().unwrap();
        let input = d.path().join("wall_n.png");
        image::RgbImage::from_pixel(8, 8, image::Rgb([128, 128, 255]))
            .save(&input)
            .unwrap();
        let out = d.path().join("out");
        let req = BatchRequest::new(vec![input], out, engine::config::Target::Cs);
        let events = Arc::new(engine::events::VecSink::default());
        let rep = engine::events::Reporter::new(events.clone(), "b");
        let engine = Engine::new().unwrap();
        engine.plan(req, &rep, &CancelToken::default()).unwrap();
        let mut events = events.take();
        events.retain(|e| matches!(e.kind, EventKind::FilePlanned { .. }));
        assert_eq!(events.len(), 1);
        events
    }

    #[test]
    fn no_progress_line_follows_the_final_text() {
        use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
        struct Out(Sender<String>);
        impl Write for Out {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.send(String::from_utf8(b.to_vec()).unwrap()).unwrap();
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let long = Duration::from_secs(10);
        let ((said, says), (paused, in_pause), (end, ended)) = (channel(), channel(), channel());
        let out = Out(said.clone());
        let pause = move || {
            paused.send(()).unwrap();
            ended.recv().unwrap();
        };
        let line = || "still working".to_string();
        let p = Progress::spawn(Duration::from_millis(1), line, out, pause);
        // The control: a line comes, whole, while nothing has stopped it.
        in_pause.recv_timeout(long).unwrap();
        end.send(()).unwrap();
        assert_eq!(says.recv_timeout(long).unwrap(), "still working\n");
        in_pause.recv_timeout(long).unwrap();
        let quiet = p.finish();
        said.send("final".into()).unwrap();
        drop((quiet, said));
        end.send(()).unwrap();
        assert_eq!(says.recv_timeout(long).unwrap(), "final");
        assert_eq!(says.recv_timeout(long), Err(RecvTimeoutError::Disconnected));
    }

    /// An error leaves by `?`, with no call of `finish`.
    #[test]
    fn a_dropped_progress_is_stopped() {
        let line = || "still working".to_string();
        let p = Progress::start(PROGRESS_EVERY, line, std::io::sink());
        let flag = p.0.clone();
        assert!(!*flag.lock().unwrap());
        drop(p);
        assert!(*flag.lock().unwrap());
    }

    #[test]
    fn a_stopped_run_has_its_lists_and_no_totals() {
        let end = |unmade: &[Unmade]| {
            new().render(&Outcome {
                sum: None,
                unmade,
                out: Path::new("out"),
                roots: &[],
                project: None,
                dry_run: false,
                validated: false,
                sets: &[],
                copied: 0,
                stopped: None,
            })
        };
        assert_eq!(end(&[]), "");
        let t = end(&[unmade(Why::NotRun, "a.png", "a.dds", "not started")]);
        assert!(t.ends_with("\n\nNot run (1):\n  a.png -> a.dds\n\n"), "{t}");
    }
}
