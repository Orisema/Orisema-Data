use std::process::Command;

#[test]
fn refuses_command_line_secrets_without_echoing_them() {
    let output = Command::new(env!("CARGO_BIN_EXE_orisema-data-server"))
        .args(["admin", "init", "synthetic-marker"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert_eq!(
        String::from_utf8(output.stderr).unwrap().trim(),
        "Usage: orisema-data-server [admin init | operator init-all | passwd]"
    );
}

#[test]
fn refuses_noninteractive_bootstrap() {
    let output = Command::new(env!("CARGO_BIN_EXE_orisema-data-server"))
        .args(["admin", "init"])
        .env("RUSTDB_DATABASE_URL", "postgresql://localhost/unused")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert_eq!(
        String::from_utf8(output.stderr).unwrap().trim(),
        "Use an interactive terminal for admin init"
    );
}
