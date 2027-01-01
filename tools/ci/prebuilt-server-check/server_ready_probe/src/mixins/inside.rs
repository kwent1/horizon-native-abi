fn inside(value: Mutex<State>) -> Mutex<State> {
    eprintln!("ready-server-probe: made inside");
    value
}
