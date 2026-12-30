fn main() -> Result<(), beacon_remote_agent::HostError> {
    #[cfg(windows)]
    beacon_remote_agent::failures::watch();
    #[cfg(windows)]
    beacon_remote_session::go_ahead();
    #[cfg(windows)]
    if let Some(result) =
        beacon_remote_agent::signin_endpoint::command(&std::env::args().collect::<Vec<_>>())
    {
        return result;
    }
    #[cfg(windows)]
    if let Some(result) =
        beacon_remote_agent::availability::command(&std::env::args().collect::<Vec<_>>())
    {
        return result;
    }
    if !cfg!(windows) {
        return Err("Beacon Remote agent requires Windows".into());
    }
    beacon_remote_agent::cli()
}
