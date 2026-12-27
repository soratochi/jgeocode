use std::fs;
pub fn row(lg: u32, city: &str, id: u32, town: &str) -> String {
    format!(
        "{lg},東京都,,{city},,{id},{town},,,,false,1,0,,,350000000,1390000000,350001000,1390002000,,\n"
    )
}
pub fn fixture(body: &str) -> jgeocode_builder::Result<jgeocode_builder::Build> {
    let dir = std::env::temp_dir().join(format!(
        "jgeocode-fixture-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    fs::create_dir(&dir)?;
    let header = include_str!("../../../../eval/fixtures/mini_dict/abr.csv")
        .lines()
        .next()
        .unwrap();
    fs::write(dir.join("abr.csv"), format!("{header}\n{body}"))?;
    fs::write(
        dir.join("source.json"),
        r#"{"name":"synthetic","snapshot":20261227,"license":"MIT","url":"local:test","processing":"fixture"}"#,
    )?;
    let result = jgeocode_builder::build(&dir);
    fs::remove_file(dir.join("abr.csv"))?;
    fs::remove_file(dir.join("source.json"))?;
    fs::remove_dir(dir)?;
    result
}
