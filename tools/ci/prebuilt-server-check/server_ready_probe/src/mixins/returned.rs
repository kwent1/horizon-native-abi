fn returned(value: Option<String>) -> Option<String> {
    value.map(|text| format!("{text} [ready-server-probe return]"))
}
