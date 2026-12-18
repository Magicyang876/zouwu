//! Bitwarden CLI integration. Never log its output: `list items` contains secrets.
use serde::Deserialize;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

static SESSION: OnceLock<Option<std::ffi::OsString>> = OnceLock::new();

/// Take the inherited session before starting threads; unrelated child processes must not inherit it.
pub fn take_session() {
    SESSION.get_or_init(|| {
        let value = std::env::var_os("BW_SESSION").filter(|v| !v.is_empty());
        std::env::remove_var("BW_SESSION");
        value
    });
}

#[derive(Clone, Debug, Deserialize)]
pub struct Item {
    pub id: String,
    pub name: String,
    #[serde(default)]
    login: Option<Login>,
}
#[derive(Clone, Debug, Deserialize)]
struct Login {
    #[serde(default)]
    username: Option<String>,
}
impl Item {
    pub fn username(&self) -> &str {
        self.login
            .as_ref()
            .and_then(|v| v.username.as_deref())
            .unwrap_or("")
    }
    pub fn matches(&self, query: &str) -> bool {
        let haystack = format!("{} {}", self.name, self.username()).to_lowercase();
        query
            .split_whitespace()
            .all(|word| haystack.contains(&word.to_lowercase()))
    }
}
fn run(executable: &str, args: &[&str]) -> Result<Vec<u8>, &'static str> {
    let Some(session) = SESSION.get().and_then(Option::as_ref) else {
        return Err("Bitwarden 未解锁：请在终端运行 bw unlock，并从该终端启动驺吾");
    };
    let mut cmd = Command::new(executable);
    cmd.env("BW_SESSION", session)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let output = cmd
        .output()
        .map_err(|_| "无法启动 bw：请安装 Bitwarden CLI 或检查路径")?;
    if !output.status.success() {
        return Err("Bitwarden 会话无效或已锁定：请重新运行 bw unlock 并启动驺吾");
    }
    Ok(output.stdout)
}
pub fn list(executable: &str) -> Result<Vec<Item>, &'static str> {
    let bytes = run(executable, &["list", "items", "--nointeraction"])?;
    let items: Vec<Item> = serde_json::from_slice(&bytes).map_err(|_| "无法解析 Bitwarden 条目")?;
    Ok(items
        .into_iter()
        .filter(|item| item.login.is_some())
        .collect())
}
pub fn password(executable: &str, id: &str) -> Result<String, &'static str> {
    let bytes = run(executable, &["get", "password", id, "--nointeraction"])?;
    String::from_utf8(bytes)
        .map(|mut s| {
            if s.ends_with('\n') {
                s.pop();
                if s.ends_with('\r') {
                    s.pop();
                }
            }
            s
        })
        .map_err(|_| "无法读取密码")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse_and_search_only_metadata() {
        let items: Vec<Item> = serde_json::from_str(
            r#"[{"id":"1","name":"GitHub","login":{"username":"alice","password":"secret"}}]"#,
        )
        .unwrap();
        assert!(items[0].matches("git ALICE"));
        assert!(!format!("{:?}", items[0]).contains("secret"));
    }
}
