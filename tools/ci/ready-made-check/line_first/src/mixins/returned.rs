fn returned(value: Option<String>) -> Option<String> {
    value.map(|text| format!("{text} [first]"))
}
