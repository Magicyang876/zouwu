//! Network translation backends. Call from a worker, never the UI thread.

use std::time::Duration;

use serde_json::{json, Value};

/// The free MyMemory service or an OpenAI-compatible chat completions endpoint.
pub enum Service<'a> {
    MyMemory,
    Model {
        endpoint: &'a str,
        model: &'a str,
        api_key: &'a str,
    },
}

pub fn translate(text: &str, service: Service<'_>) -> Result<String, String> {
    translate_to(text, service, None)
}

/// `target` is an explicit `zh`/`en` override, or None for automatic direction.
pub fn translate_to(
    text: &str,
    service: Service<'_>,
    target: Option<&str>,
) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("请输入要翻译的文本".into());
    }
    let target = match target {
        Some("zh") => "zh",
        Some("en") => "en",
        Some(_) => return Err("不支持的目标语言".into()),
        None => zouwu_core::translation::target_language(text),
    };
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(20))
        .redirects(0)
        .build();
    let response = match service {
        Service::MyMemory => {
            // MyMemory documents a 500-byte limit on the query, not 500 characters.
            if text.len() > 500 {
                return Err("免费服务每次最多翻译 500 字节，请缩短文本或使用模型".into());
            }
            let source = if target == "en" { "zh-CN" } else { "en" };
            agent
                .get("https://api.mymemory.translated.net/get")
                .query("q", text)
                .query("langpair", &format!("{source}|{target}"))
                .call()
        }
        Service::Model {
            endpoint,
            model,
            api_key,
        } => {
            let url = url::Url::parse(endpoint).map_err(|_| "模型地址无效".to_string())?;
            let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
            if (url.scheme() != "https" && !(url.scheme() == "http" && local))
                || !url.username().is_empty()
                || url.password().is_some()
            {
                return Err("模型地址必须使用 HTTPS（本机除外），且不能包含用户信息".into());
            }
            if model.trim().is_empty() {
                return Err("请填写模型名称".into());
            }
            let language = if target == "en" {
                "English"
            } else {
                "Simplified Chinese"
            };
            let mut request = agent.post(endpoint).set("Content-Type", "application/json");
            if !api_key.is_empty() {
                request = request.set("Authorization", &format!("Bearer {api_key}"));
            }
            request.send_json(json!({
                "model": model,
                "messages": [
                    {"role": "system", "content": format!("Translate the user's text into {language}. Return only the translation.")},
                    {"role": "user", "content": text}
                ]
            }))
        }
    };
    // Errors may contain the URL, which for MyMemory contains the user's text.
    let response = response.map_err(|error| match error {
        ureq::Error::Status(code, _) => format!("翻译服务返回 HTTP {code}"),
        ureq::Error::Transport(_) => "无法连接翻译服务，请检查网络或服务地址".into(),
    })?;
    use std::io::Read;
    let body: Value = serde_json::from_reader(response.into_reader().take(1_048_576))
        .map_err(|_| "翻译服务返回了无效或过大的 JSON".to_string())?;
    parse_response(&body)
}

fn parse_response(body: &Value) -> Result<String, String> {
    if let Some(status) = body.get("responseStatus") {
        let code = status
            .as_u64()
            .or_else(|| status.as_str().and_then(|s| s.parse().ok()));
        if code != Some(200) {
            return Err("免费翻译服务返回错误或额度已用完".into());
        }
    }
    body.pointer("/responseData/translatedText")
        .or_else(|| body.pointer("/choices/0/message/content"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .ok_or_else(|| "翻译服务没有返回译文".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_sends_openai_request_to_local_server() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!(
            "http://{}/v1/chat/completions",
            listener.local_addr().unwrap()
        );
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut buf = [0; 4096];
            loop {
                let n = stream.read(&mut buf).unwrap();
                assert!(n > 0);
                request.extend_from_slice(&buf[..n]);
                if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&request[..end]);
                    let len: usize = headers
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse().unwrap())
                        })
                        .unwrap();
                    if request.len() >= end + 4 + len {
                        break;
                    }
                }
            }
            let body = r#"{"choices":[{"message":{"content":"Hello"}}]}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
            request
        });
        let result = translate_to(
            "你好",
            Service::Model {
                endpoint: &endpoint,
                model: "test-model",
                api_key: "test-key",
            },
            None,
        )
        .unwrap();
        assert_eq!(result, "Hello");
        let request = server.join().unwrap();
        let end = request.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let headers = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
        assert!(headers.contains("authorization: bearer test-key"));
        let body: Value = serde_json::from_slice(&request[end + 4..]).unwrap();
        assert_eq!(body["model"], "test-model");
        assert_eq!(body["messages"][1]["content"], "你好");
        assert!(body["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("English"));
    }

    #[test]
    fn parses_responses_and_rejects_errors() {
        assert_eq!(
            parse_response(
                &json!({"responseStatus": 200, "responseData": {"translatedText": "你好"}})
            )
            .unwrap(),
            "你好"
        );
        assert_eq!(
            parse_response(&json!({"choices": [{"message": {"content": "hello"}}]})).unwrap(),
            "hello"
        );
        assert!(parse_response(
            &json!({"responseStatus": 429, "responseData": {"translatedText": "quota"}})
        )
        .is_err());
        assert!(parse_response(
            &json!({"responseStatus": "403", "responseData": {"translatedText": "quota"}})
        )
        .is_err());
        assert!(parse_response(&json!({})).is_err());
        assert!(translate("", Service::MyMemory).is_err());
        assert!(translate(&"x".repeat(501), Service::MyMemory).is_err());
    }
}
