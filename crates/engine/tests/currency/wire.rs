use serde_json::Value;

// The two adjacent members copied from the v3.3.0 Task 1 evidence records.
pub fn seed(record: &Value, fixture: &str) -> String {
    let mut fields = record.as_object().unwrap().clone();
    let released: Value = serde_json::from_str(fixture).unwrap();
    for key in ["profile", "profile_sha256"] {
        assert_eq!(fields.remove(key).unwrap(), released[key], "{key}");
    }
    let rest = serde_json::to_string(&fields).unwrap();
    format!(
        "{},{}}}\n",
        rest.strip_suffix('}').unwrap(),
        members(fixture)
    )
}

pub fn assert_members(line: &str, fixture: &str) {
    let (profile, hash) = members(fixture).split_once(",\"profile_sha256\":").unwrap();
    let hash_start = line.split_once("\"profile_sha256\":").unwrap().1;
    assert!(
        hash_start.starts_with(hash),
        "profile_sha256 bytes changed: {line}"
    );
    assert!(line.contains(profile), "profile bytes changed: {line}");
}

fn members(fixture: &str) -> &str {
    fixture
        .trim_end()
        .strip_prefix('{')
        .unwrap()
        .strip_suffix('}')
        .unwrap()
}
