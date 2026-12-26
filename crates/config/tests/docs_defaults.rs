//! The configuration reference (`docs/guides/configuration.md` and its Spanish twin) against the values
//! the code really uses: every row's default is compared with what [`radixd_config::effective`]
//! gives for the smallest `full` file and the smallest `validator` file. Defaults computed in
//! functions (per node type, from another key, from the machine) are covered too, which the
//! constants-only gate `scripts/qa/config-docs.py` cannot see.

use std::collections::BTreeMap;

/// The words each page uses for the forms a default cell may take.
struct Forms {
    page: &'static str,
    required: &'static str,
    per_type: &'static str,
    same_as: &'static str,
    cores: &'static str,
    empty: [&'static str; 3],
    /// A cell that is another key times a fraction.
    parts: [(&'static str, &'static str, u32, u32); 2],
}

const EN: Forms = Forms {
    page: "docs/guides/configuration.md",
    required: "required",
    per_type: "for",
    same_as: "same as `",
    cores: "half of this machine's cores, at least 1",
    empty: ["none", "written by `init`", "unset:"],
    parts: [
        (
            "an eighth of `index.api_read_threads` (125 for each thread)",
            "index.api_read_threads",
            1000,
            8,
        ),
        (
            "ten times `public.client_work_ms`",
            "public.client_work_ms",
            10,
            1,
        ),
    ],
};

const ES: Forms = Forms {
    page: "docs/guides/configuration.es.md",
    required: "obligatoria",
    per_type: "en",
    same_as: "igual que `",
    cores: "la mitad de los núcleos de esta máquina, como mínimo 1",
    empty: ["ninguno", "lo escribe `init`", "sin poner:"],
    parts: [
        (
            "un octavo de `index.api_read_threads` (125 por cada hilo)",
            "index.api_read_threads",
            1000,
            8,
        ),
        (
            "diez veces `public.client_work_ms`",
            "public.client_work_ms",
            10,
            1,
        ),
    ],
};

const TYPES: [&str; 2] = ["full", "validator"];

fn effective(node_type: &str) -> Result<BTreeMap<String, String>, radixd_config::ConfigError> {
    let text = format!("schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"{node_type}\"\n");
    let checked = radixd_config::check(&text, [])?;
    Ok(radixd_config::effective(&checked.config))
}

/// `{key: default cell}` of every table row whose first cell is one code span.
fn rows(page: &str) -> BTreeMap<String, String> {
    page.lines()
        .filter_map(|line| {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            let key = cells.get(1)?.strip_prefix('`')?.strip_suffix('`')?;
            (!key.contains('`') && cells.len() >= 5).then(|| (key.to_owned(), cells[3].to_owned()))
        })
        .collect()
}

fn code_spans(cell: &str) -> Vec<&str> {
    cell.split('`').skip(1).step_by(2).collect()
}

/// What is wrong with one row, if anything. `values` holds the effective value per node type.
fn wrong(
    forms: &Forms,
    key: &str,
    cell: &str,
    values: &[BTreeMap<String, String>; 2],
) -> Option<String> {
    let each = |want: &dyn Fn(usize) -> String| {
        (0..2).find_map(|t| {
            let got = &values[t][key];
            (*got != want(t)).then(|| {
                format!(
                    "{key}: `{got}` for {}, the page says `{}`",
                    TYPES[t],
                    want(t)
                )
            })
        })
    };
    let spans = code_spans(cell);
    if cell.contains(forms.required) {
        // Set by the file; any code span is the only value the schema accepts.
        return spans.first().and_then(|v| each(&|_| (*v).to_owned()));
    }
    if TYPES
        .iter()
        .all(|t| cell.contains(&format!("{} `{t}`", forms.per_type)))
    {
        let of = |t: usize| {
            let pos = spans.iter().position(|s| *s == TYPES[t]).unwrap_or(0);
            pos.checked_sub(1)
                .map_or_else(String::new, |p| spans[p].to_owned())
        };
        return each(&of);
    }
    if let Some(rest) = cell.strip_prefix(forms.same_as) {
        let other = rest.trim_end_matches('`');
        return each(&|t| {
            values[t]
                .get(other)
                .cloned()
                .unwrap_or_else(|| format!("<no key {other}>"))
        });
    }
    if cell == forms.cores {
        let cores = std::thread::available_parallelism().map_or(2, std::num::NonZero::get);
        return each(&|_| (cores / 2).clamp(1, 512).to_string());
    }
    if let Some((_, of, times, over)) = forms.parts.iter().find(|part| part.0 == cell) {
        return each(&|t| {
            let other = values[t].get(*of).and_then(|v| v.parse::<u32>().ok());
            other.map_or_else(
                || format!("<no number {of}>"),
                |n| (n * times / over).to_string(),
            )
        });
    }
    if forms.empty.iter().any(|e| cell.starts_with(e)) {
        return each(&|_| String::new());
    }
    match spans.as_slice() {
        // Alone, or with what it means after a colon.
        [one] if cell == format!("`{one}`") || cell.starts_with(&format!("`{one}`: ")) => {
            each(&|_| (*one).to_owned())
        }
        _ => Some(format!(
            "{key}: default cell `{cell}` has no form this test knows"
        )),
    }
}

fn problems(forms: &Forms, page: &str, values: &[BTreeMap<String, String>; 2]) -> Vec<String> {
    let table = rows(page);
    let mut found: Vec<String> = values[0]
        .keys()
        .filter(|k| !table.contains_key(*k))
        .map(|k| format!("{}: no row for {k}", forms.page))
        .collect();
    for (key, cell) in &table {
        if !values[0].contains_key(key) {
            found.push(format!("{}: row {key} is not a key", forms.page));
        } else if let Some(p) = wrong(forms, key, cell, values) {
            found.push(format!("{}: {p}", forms.page));
        }
    }
    found
}

fn page(path: &str) -> std::io::Result<String> {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../");
    std::fs::read_to_string(format!("{root}{path}"))
}

#[test]
fn every_documented_default_is_the_one_the_code_uses() -> Result<(), Box<dyn std::error::Error>> {
    let values = [effective("full")?, effective("validator")?];
    for forms in [&EN, &ES] {
        let found = problems(forms, &page(forms.page)?, &values);
        assert!(found.is_empty(), "{found:#?}");
    }
    Ok(())
}

/// Each kind of drift is caught, so the test above cannot pass by checking nothing.
#[test]
fn each_kind_of_drift_is_caught() -> Result<(), Box<dyn std::error::Error>> {
    let values = [effective("full")?, effective("validator")?];
    let sound = page(EN.page)?;
    assert!(problems(&EN, &sound, &values).is_empty());
    let drifts = [
        ("| `seed` |", "| `genesis` |"),
        (
            "`true` for `full`, `false` for `validator`",
            "`false` for `full`, `true` for `validator`",
        ),
        ("| `true` |", "| `false` |"),
        ("| `private` |", "| `public` |"),
        ("| `false` |", "| `true` |"),
        ("same as `archive.enabled`", "same as `metrics.enabled`"),
        (
            "half of this machine's cores, at least 1",
            "all of this machine's cores",
        ),
        ("| written by `init` |", "| `/opt/radixd` |"),
        ("| `[::]:5209`: ", "| `[::]:5210`: "),
        ("ten times `public.client_work_ms`", "ten times `index.dir`"),
        (
            "| ten times `public.client_work_ms` |",
            "| an eighth of `index.api_read_threads` (125 for each thread) |",
        ),
    ];
    for (from, to) in drifts {
        assert!(sound.contains(from), "the page no longer has {from:?}");
        let changed = sound.replacen(from, to, 1);
        assert!(
            !problems(&EN, &changed, &values).is_empty(),
            "not caught: {from:?} → {to:?}"
        );
    }
    let without_row = sound
        .lines()
        .filter(|l| !l.starts_with("| `iroh.serve`"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !problems(&EN, &without_row, &values).is_empty(),
        "a missing row is not caught"
    );
    Ok(())
}
