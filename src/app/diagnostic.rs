// Shared by the CLI and the in-memory checker in their own module scopes.
const BUILTINS: &[&str] = &["matched", "append", "sorted", "ascii", "recover"];

#[derive(Debug, Serialize)]
struct Fault {
    #[serde(flatten)]
    at: Pos,
    code: &'static str,
    phase: &'static str,
    message: String,
    hint: &'static str,
    // Match a missing definition without relying on the diagnostic wording.
    #[serde(skip)]
    unresolved: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    impact: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    condition: Option<Pos>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    difference_path: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    details: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    input_path: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_path: Option<Vec<Value>>,
}
