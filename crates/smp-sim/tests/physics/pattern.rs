//! The cases of the plugin's own tests for `<pattern>` (tests/patterns), and what it does beyond them.
use roxmltree::Document;
use smp_sim::pattern::{expand, shared, Shared};

fn with(inside: &str, files: &[(&str, &str)]) -> Result<(Option<String>, Vec<String>), String> {
    let text = format!("<system>{inside}</system>");
    let files: Vec<Shared> = files
        .iter()
        .map(|(n, t)| Shared {
            name: n.to_string(),
            text: format!("<patterns>{t}</patterns>"),
        })
        .collect();
    expand(&text, &files)
}

/// The elements, each as its name, its attributes and its text.
fn flat(text: &str) -> Vec<String> {
    let doc = Document::parse(text).unwrap();
    let all = doc
        .root_element()
        .descendants()
        .filter(|n| n.is_element())
        .skip(1);
    let one = |n: roxmltree::Node| {
        let own = n
            .attributes()
            .filter(|a| a.name() != "_fsmp_ln")
            .map(|a| format!(" {}={}", a.name(), a.value()));
        format!(
            "{}{} {}",
            n.tag_name().name(),
            own.collect::<String>(),
            n.text().unwrap_or_default()
        )
        .trim_end()
        .to_string()
    };
    all.map(one).collect()
}

fn ok(inside: &str) -> Vec<String> {
    flat(&with(inside, &[]).unwrap().0.unwrap())
}

fn def(name: &str, inside: &str) -> String {
    format!("<pattern-default name='{name}'>{inside}</pattern-default>")
}

#[test]
fn a_file_without_patterns_stays_as_it_is() {
    assert_eq!(with("<bone name='a'/>", &[]), Ok((None, vec![])));
    // Only a comment has the word, so the plugin doesn't unroll the other thing either.
    assert_eq!(
        with(
            "<!-- <pattern --><repeat var='i' count='2'><bone name='a'/></repeat>",
            &[]
        ),
        Ok((None, vec![]))
    );
}

#[test]
fn values_get_into_attributes_and_text() {
    let p = def(
        "p",
        "<param name='n'/><param name='rows' default='4'/><body><bone name='${n}'><mass>${ rows }.5</mass></bone></body>",
    );
    assert_eq!(
        ok(&format!("{p}<pattern name='p' n='A &amp; &quot;&lt;B'/>")),
        ["bone name=A & \"<B", "mass 4.5"]
    );
    assert_eq!(
        ok(&format!(
            "<pattern name='p' n='x' rows='-1'/><bone name='z'/>{p}"
        )),
        ["bone name=x", "mass -1.5", "bone name=z"]
    );
}

#[test]
fn a_cape_and_a_tissue() {
    let cape = def(
        "cape",
        "<param name='p'/><body><repeat var='i' count='3'><bone name='${p}_${i}'/></repeat>
        <repeat var='i' count='2' from='1'><link a='${p}_${i-1}' b='${p}_${i}'/></repeat></body>",
    );
    let want = [
        "bone name=K_0",
        "bone name=K_1",
        "bone name=K_2",
        "link a=K_0 b=K_1",
        "link a=K_1 b=K_2",
    ];
    assert_eq!(ok(&format!("{cape}<pattern name='cape' p='K'/>")), want);
    let tissue = def(
        "tissue",
        "<param name='rows'/><param name='cols'/><body>
        <repeat var='i' count='${rows}'><repeat var='j' count='${cols}'><bone name='${i}_${j}'/></repeat></repeat>
        <repeat var='i' count='${rows-1}'><repeat var='j' count='${cols-1}'><link a='${i}_${j}' b='${i+1}_${j+1}'/></repeat></repeat></body>",
    );
    let pairs =
        |rows: usize, cols: usize| (0..rows).flat_map(move |i| (0..cols).map(move |j| (i, j)));
    let bones = pairs(4, 3).map(|(i, j)| format!("bone name={i}_{j}"));
    let links = pairs(3, 2).map(|(i, j)| format!("link a={i}_{j} b={}_{}", i + 1, j + 1));
    let want: Vec<String> = bones.chain(links).collect();
    assert_eq!(
        ok(&format!(
            "{tissue}<pattern name='tissue' rows='4' cols='3'/>"
        )),
        want
    );
    // In a file with patterns <repeat> works outside of them too, and an inner name hides the outer one.
    let loose = "<repeat var='i' count='2' from='5'><pattern name='one' x='${i}'/><repeat var='i' count='1'><b i='${i}'/></repeat></repeat>";
    let one = def("one", "<param name='x'/><body><a x='${x+1}'/></body>");
    assert_eq!(
        ok(&format!("{one}{loose}")),
        ["a x=6", "b i=0", "a x=7", "b i=0"]
    );
}

#[test]
fn what_the_plugin_refuses_is_an_error() {
    let p = |inside: &str| format!("{}<pattern name='p'/>", def("p", inside));
    let body = |inside: &str| p(&format!("<body>{inside}</body>"));
    let deep = |n: usize| {
        let each = (0..n).map(|i| {
            def(
                &format!("p{i}"),
                &format!("<body><pattern name='p{}'/></body>", i + 1),
            )
        });
        format!(
            "{}{}<pattern name='p0'/>",
            each.collect::<String>(),
            def(&format!("p{n}"), "<body><b/></body>")
        )
    };
    assert_eq!(ok(&deep(7)), ["b"]);
    for (inside, says) in [
        (
            "<bone name='a' _fsmp_pat='7'/><pattern name='p'/>".into(),
            "_fsmp_pat",
        ),
        (p("<param name='n'/><body/>"), "needs 'n'"),
        (body("<b n='${ghost}'/>"), "'${ghost}'"),
        (body("<b>${1}</b>"), "no name"),
        (body("<b n='${i'/>"), "without }"),
        ("<pattern name='nope'/>".into(), "no pattern 'nope'"),
        ("<pattern/>".into(), "<pattern> has no name"),
        (
            format!("{}<pattern name='p' prfix='y'/>", def("p", "<body/>")),
            "'prfix'",
        ),
        (body("<repeat var='i' count='abc'/>"), "no whole number"),
        (body("<repeat var='i' count='1.0'/>"), "no whole number"),
        (body("<repeat var='i' count='-1'/>"), "0 to 10000"),
        (body("<repeat var='i' count='10001'/>"), "0 to 10000"),
        (body("<repeat count='1'/>"), "no var"),
        (body("<repeat var='i'/>"), "no count"),
        (
            p("<param name='s' default='abc'/><body><b n='${s+1}'/></body>"),
            "no whole number",
        ),
        (
            p("<param name='s' default='2'/><body><b n='${s*2}'/></body>"),
            "add or take away",
        ),
        (body("<pattern name='p'/>"), "use itself"),
        (deep(8), "use itself"),
        (
            body("<repeat var='i' count='300'><repeat var='j' count='200'><b/></repeat></repeat>"),
            "50000",
        ),
        (def("p", "<body/>") + &p("<body/>"), "there twice"),
        (p("<param name='n' default=''/>"), "no <body>"),
        (p("<body/><body/>"), "more than one <body>"),
        (p("<param name='n'/><param name='n'/><body/>"), "twice"),
        (p("<param/><body/>"), "has no name"),
        (p("<bone/><body/>"), "doesn't belong"),
        (
            "<pattern-default><body/></pattern-default>".into(),
            "has no name",
        ),
    ] {
        let e = with(&inside, &[]).unwrap_err();
        assert!(
            e.contains(says) && e.starts_with("line 1: "),
            "{inside}: {e}"
        );
    }
}

#[test]
fn patterns_for_all_files() {
    let bone = |name: &str, more: &str, bone: &str| {
        format!("<pattern-default name='{name}' {more}><body><bone name='{bone}'/></body></pattern-default>")
    };
    let gets = |inside: &str, files: &[(&str, &str)]| {
        with(inside, files).map(|(t, notes)| (flat(&t.unwrap()), notes))
    };
    let a = bone("c", "", "A");
    assert_eq!(
        gets("<pattern name='c'/>", &[("a.xml", &a)]),
        Ok((vec!["bone name=A".into()], vec![]))
    );
    let mine = bone("cape", "author='me'", "x");
    assert_eq!(
        gets("<pattern name='me.cape'/>", &[("a.xml", &mine)])
            .unwrap()
            .0,
        ["bone name=x"]
    );
    assert!(gets("<pattern name='cape'/>", &[("a.xml", &mine)])
        .unwrap_err()
        .contains("hdtSkinnedMeshConfigs\\patterns"));
    let two = bone("c", "version='1'", "v1") + &bone("c", "version='2'", "v2");
    assert_eq!(
        gets("<pattern name='c' version='2'/>", &[("a.xml", &two)])
            .unwrap()
            .0,
        ["bone name=v2"]
    );
    assert_eq!(
        gets(
            "<pattern name='c'/>",
            &[("a.xml", &bone("c", "version='1'", "v1"))]
        )
        .unwrap()
        .0,
        ["bone name=v1"]
    );
    assert_eq!(
        gets("<pattern name='c'/>", &[("a.xml", &(two.clone() + &a))])
            .unwrap()
            .0,
        ["bone name=A"]
    );
    assert!(gets("<pattern name='c'/>", &[("a.xml", &two)])
        .unwrap_err()
        .contains("several versions"));
    assert!(gets("<pattern name='c' version='9'/>", &[("a.xml", &two)])
        .unwrap_err()
        .contains("no version '9'"));
    // The later file wins, and the physics file before all.
    let b = bone("c", "", "B");
    let (got, notes) = gets("<pattern name='c'/>", &[("a.xml", &a), ("b.xml", &b)]).unwrap();
    assert_eq!(
        (got, notes),
        (
            vec!["bone name=B".into()],
            vec!["pattern c of b.xml takes the place of that of a.xml".into()]
        )
    );
    assert_eq!(
        gets(
            &(bone("c", "", "F") + "<pattern name='c'/>"),
            &[("a.xml", &a)]
        )
        .unwrap()
        .0,
        ["bone name=F"]
    );
    // A shared file with a mistake takes the physics from every file that uses patterns.
    for bad in [
        a.clone() + &a,
        "<pattern-default name='q'/>".into(),
        format!("{a}<b _fsmp_ln='3'/>"),
        format!("{a}<b>"),
    ] {
        assert!(
            gets("<pattern name='c'/>", &[("bad.xml", &bad)])
                .unwrap_err()
                .contains("bad.xml"),
            "{bad}"
        );
    }
}

#[test]
fn the_patterns_folder_is_read_by_file_name() {
    let at = std::env::temp_dir().join(format!("smp-sim-patterns-{}", std::process::id()));
    let (one, two) = (at.join("one"), at.join("two"));
    for (dir, name, text) in [
        (&one, "05_ä.xml", "<patterns/>"),
        (&one, "02_b.XML", "\u{feff}<patterns/>"),
        (&one, "03_c.txt", "<patterns/>"),
        (&one, "04_d.xml", ""),
        (&two, "01_a.xml", "<patterns/>"),
        (&two, "05_Ä.xml", "<patterns>two</patterns>"),
    ] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(name), text).unwrap();
    }
    let got = shared(&[one, two]);
    std::fs::remove_dir_all(&at).unwrap();
    let got: Vec<_> = got.unwrap().into_iter().map(|s| (s.name, s.text)).collect();
    let want = [
        ("01_a.xml", "<patterns/>"),
        ("02_b.XML", "<patterns/>"),
        ("05_Ä.xml", "<patterns>two</patterns>"),
    ];
    assert_eq!(got, want.map(|(n, t)| (n.to_string(), t.to_string())));
    assert!(shared(&[at]).is_err_and(|e| e.contains("smp-sim-patterns")));
}

/// The plugin's first reader takes more than XML allows.
#[test]
fn files_that_only_the_plugin_reads() {
    let go = |text: &str, files: &[(&str, &str)]| {
        let files: Vec<Shared> = files
            .iter()
            .map(|(n, t)| Shared {
                name: n.to_string(),
                text: t.to_string(),
            })
            .collect();
        expand(text, &files).map(|(t, _)| flat(&t.unwrap()))
    };
    let two = "<?xml version='1.0'?>\n<!-- ---- Hair --- -->\n<pattern-default name='a'><body><a/></body></pattern-default>
        <pattern-default name='b'><body><b/></body></pattern-default>";
    let uses = "<system><!-- -- --><pattern name='a'/><pattern name='b'/></system>";
    assert_eq!(go(uses, &[("two.xml", two)]).unwrap(), ["a", "b"]);
    assert_eq!(go(&format!("{two}{uses}"), &[]).unwrap(), ["a", "b"]);
    // A : is a letter like any other.
    assert!(with(
        "<pattern-default name='p'><body/></pattern-default><pattern xmlns='x' name='p'/>",
        &[]
    )
    .unwrap_err()
    .contains("'xmlns'"));
    let odd = |inside: &str| {
        with(
            &(def("p", &format!("<body>{inside}</body>")) + "<pattern name='p'/>"),
            &[],
        )
    };
    assert!(odd("<s:repeat var='i' count='2'><b n='${i}'/></s:repeat>")
        .unwrap_err()
        .contains("'${i}'"));
    assert!(odd("<b s:n='${i}'/>").unwrap_err().contains("'${i}'"));
    assert_eq!(flat(&odd("<s:b s:n='1'/>").unwrap().0.unwrap()), ["s_b"]);
    assert_eq!(
        flat(&odd("<b m:id='1' m_id='2'/>").unwrap().0.unwrap()),
        ["b m_id=2"]
    );
    // Only what is inside counts, not the lines around it.
    let text = odd("<shared>\n  <![CDATA[private]]>\n</shared><m>&lt;1&#x41;&odd;&</m>")
        .unwrap()
        .0
        .unwrap();
    assert!(
        text.contains(">private</shared>") && text.contains(">&lt;1A&amp;odd;&amp;</m>"),
        "{text}"
    );
}

#[test]
fn a_file_that_nobody_reads_is_told_with_its_line() {
    for (text, says) in [
        (
            "<pattern>\n<a>\n</pattern>",
            "line 3: </pattern> closes nothing",
        ),
        ("<pattern>\n<a>\n", "line 2: <a> is never closed"),
        ("<pattern/></pattern>", "line 1: </pattern> closes nothing"),
        ("<pattern/>\n<!-- x", "line 2: <!-- without -->"),
        ("<pattern/>\n< a/>", "line 2: a < that begins nothing"),
        ("<pattern a=1/>", "line 1: <pattern> isn't written right"),
        ("<pattern a='1'b='2'/>", "isn't written right"),
        ("<pattern a='1/>", "isn't written right"),
        ("<pattern a", "isn't written right"),
        ("<!-- <pattern -->", "no element"),
        (
            "<pattern/>\n<!- Hair -->",
            "line 2: a < that begins nothing",
        ),
        ("<pattern><!DOCTYPE x></pattern>", "a < that begins nothing"),
        (
            "<pattern>\n<?xml version='1.0'?></pattern>",
            "line 2: <?xml ...?> belongs at the top",
        ),
    ] {
        let e = expand(text, &[]).unwrap_err();
        assert!(e.contains(says), "{text}: {e}");
    }
}
