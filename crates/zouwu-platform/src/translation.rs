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

const BILIBILI_ENDPOINT: &str = "https://index-translate.bilibili.com/v1/chat/completions";
const BILIBILI_MODEL: &str = "Index-Translate-9B";

/// Dropdown order is shared with the native window.
pub const SERVICE_LABELS: [&str; 3] = ["免费 MyMemory（英↔中）", "自定义模型", "Bilibili 翻译"];

pub fn service_index(name: &str) -> usize {
    if name.eq_ignore_ascii_case("model") {
        1
    } else if name.eq_ignore_ascii_case("bilibili") {
        2
    } else {
        0
    }
}

fn bilibili_service() -> Service<'static> {
    Service::Model {
        endpoint: BILIBILI_ENDPOINT,
        model: BILIBILI_MODEL,
        api_key: "",
    }
}

pub fn translate_selected(
    text: &str,
    index: usize,
    config: &zouwu_core::config::TranslationCfg,
    target: Option<&str>,
) -> Result<String, String> {
    match index {
        1 => {
            let key = if config.api_key_env.trim().is_empty() {
                String::new()
            } else {
                std::env::var(&config.api_key_env).unwrap_or_default()
            };
            if !config.api_key_env.trim().is_empty() && key.is_empty() {
                return Err(format!(
                    "未找到密钥环境变量 {}；本地无密钥模型可将 api_key_env 留空",
                    config.api_key_env
                ));
            }
            translate_to(
                text,
                Service::Model {
                    endpoint: &config.endpoint,
                    model: &config.model,
                    api_key: &key,
                },
                target,
            )
        }
        2 => translate_internal(text, bilibili_service(), target, true),
        _ => translate_to(text, Service::MyMemory, target),
    }
}

fn model_body(model: &str, text: &str, language: &str, bilibili: bool) -> Value {
    let mut body = json!({
        "model": model,
        "messages": [
            {"role": "system", "content": format!("Translate the user's text into {language}. Return only the translation.")},
            {"role": "user", "content": text}
        ]
    });
    if bilibili {
        body["stream"] = json!(true);
        body["temperature"] = json!(0);
        body["max_tokens"] = json!(4096);
        body["chat_template_kwargs"] = json!({"enable_thinking": false});
    }
    body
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
    translate_internal(text, service, target, false)
}

fn translate_internal(
    text: &str,
    service: Service<'_>,
    target: Option<&str>,
    bilibili: bool,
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
        .timeout(Duration::from_secs(if bilibili { 120 } else { 20 }))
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
            if bilibili {
                request = request.set("User-Agent", "Index-Translate-Client/1.0");
            }
            if !api_key.is_empty() {
                request = request.set("Authorization", &format!("Bearer {api_key}"));
            }
            request.send_json(model_body(model, text, language, bilibili))
        }
    };
    // Errors may contain the URL, which for MyMemory contains the user's text.
    let response = response.map_err(|error| match error {
        ureq::Error::Status(code, _) => format!("翻译服务返回 HTTP {code}"),
        ureq::Error::Transport(_) => "无法连接翻译服务，请检查网络或服务地址".into(),
    })?;
    if bilibili {
        return parse_sse(response.into_reader());
    }
    use std::io::Read;
    let body: Value = serde_json::from_reader(response.into_reader().take(1_048_576))
        .map_err(|_| "翻译服务返回了无效或过大的 JSON".to_string())?;
    parse_response(&body)
}

// Bound the entire wire response, including framing and ignored events.
fn parse_sse(reader: impl std::io::Read) -> Result<String, String> {
    use std::io::{BufRead, BufReader};
    const LIMIT: u64 = 1_048_576;
    let mut reader = BufReader::new(reader.take(LIMIT + 1));
    let mut line = Vec::new();
    let mut data = Vec::new();
    let mut total = 0_u64;
    let mut result = String::new();
    let mut event_error = false;
    loop {
        line.clear();
        let n = reader
            .read_until(b'\n', &mut line)
            .map_err(|_| "读取翻译流失败".to_string())?;
        total += n as u64;
        if total > LIMIT {
            return Err("翻译流过大".into());
        }
        if n == 0 {
            return Err("翻译流意外结束".into());
        }
        if line.last() == Some(&b'\n') {
            line.pop();
        }
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        if line.is_empty() {
            if event_error {
                return Err("翻译服务返回错误".into());
            }
            if data.is_empty() {
                continue;
            }
            if data == b"[DONE]" {
                return if result.trim().is_empty() {
                    Err("翻译服务没有返回译文".into())
                } else {
                    Ok(result)
                };
            }
            let event: Value = serde_json::from_slice(&data)
                .map_err(|_| "翻译服务返回了无效的流数据".to_string())?;
            if event.get("error").is_some() {
                return Err("翻译服务返回错误".into());
            }
            if let Some(content) = event.pointer("/choices/0/delta/content") {
                if !content.is_null() {
                    result.push_str(
                        content
                            .as_str()
                            .ok_or_else(|| "翻译服务返回了无效的流数据".to_string())?,
                    );
                }
            }
            data.clear();
        } else if let Some(value) = line.strip_prefix(b"event:") {
            event_error = value.strip_prefix(b" ").unwrap_or(value) == b"error";
        } else if let Some(value) = line.strip_prefix(b"data:") {
            if !data.is_empty() {
                data.push(b'\n');
            }
            data.extend_from_slice(value.strip_prefix(b" ").unwrap_or(value));
        }
    }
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
    fn service_mapping_and_bilibili_request() {
        let config = zouwu_core::config::Config::from_toml("[translation]\nservice = 'bilibili'")
            .unwrap()
            .translation;
        assert_eq!(service_index(&config.service), 2);
        match bilibili_service() {
            Service::Model {
                endpoint,
                model,
                api_key,
            } => {
                assert_eq!(endpoint, BILIBILI_ENDPOINT);
                assert_eq!(model, BILIBILI_MODEL);
                assert!(api_key.is_empty());
            }
            _ => panic!("expected model"),
        }
        let config = zouwu_core::config::TranslationCfg::default();
        assert_eq!(service_index(&config.service), 0);
        assert_eq!(service_index("MODEL"), 1);
        assert_eq!(service_index("BiliBili"), 2);
        assert_eq!(service_index("unknown"), 0);
        assert_eq!(SERVICE_LABELS.len(), 3);
        assert_eq!(
            BILIBILI_ENDPOINT,
            "https://index-translate.bilibili.com/v1/chat/completions"
        );
        let body = model_body(BILIBILI_MODEL, "hello", "Simplified Chinese", true);
        assert_eq!(body["model"], "Index-Translate-9B");
        assert_eq!(body["stream"], true);
        assert_eq!(body["temperature"], 0);
        assert_eq!(body["max_tokens"], 4096);
        assert_eq!(body["chat_template_kwargs"]["enable_thinking"], false);
        let generic = model_body("test", "hello", "English", false);
        assert!(generic.get("temperature").is_none());
        assert!(generic.get("chat_template_kwargs").is_none());
    }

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
    fn bilibili_stream_over_http() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        fn run(status: &str, response: Vec<u8>) -> (Result<String, String>, Vec<u8>) {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let endpoint = format!(
                "http://{}/v1/chat/completions",
                listener.local_addr().unwrap()
            );
            let status = status.to_owned();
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
                            .find_map(|l| {
                                let (name, value) = l.split_once(':')?;
                                name.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse().unwrap())
                            })
                            .unwrap();
                        if request.len() >= end + 4 + len {
                            break;
                        }
                    }
                }
                write!(stream, "HTTP/1.1 {}\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", status, response.len()).unwrap();
                // Split UTF-8 and event framing across network writes.
                for chunk in response.chunks(2) {
                    if stream.write_all(chunk).is_err() {
                        break;
                    }
                }
                request
            });
            let result = translate_internal(
                "private input",
                Service::Model {
                    endpoint: &endpoint,
                    model: BILIBILI_MODEL,
                    api_key: "",
                },
                Some("zh"),
                true,
            );
            (result, server.join().unwrap())
        }
        let events = "data: {\"choices\":[{\"delta\":{\"content\":\"你\"}}]}\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"好\"}}]}\n\ndata: [DONE]\n\n";
        let (result, request) = run("200 OK", events.as_bytes().to_vec());
        assert_eq!(result.unwrap(), "你好");
        let end = request.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let headers = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
        assert!(headers.contains("user-agent: index-translate-client/1.0"));
        assert!(!headers.contains("authorization:"));
        let body: Value = serde_json::from_slice(&request[end + 4..]).unwrap();
        assert_eq!(body["model"], "Index-Translate-9B");
        assert_eq!(body["stream"], true);
        assert_eq!(body["messages"][1]["content"], "private input");
        for (status, response) in [
            ("500 Error", "private input"),
            (
                "200 OK",
                "data: {\"error\":{\"message\":\"private input\"}}\n\n",
            ),
            (
                "200 OK",
                "data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n",
            ),
            ("200 OK", "data: invalid private input\n\n"),
            (
                "200 OK",
                "event: error\ndata: {\"message\":\"private input\"}\n\n",
            ),
        ] {
            let err = run(status, response.as_bytes().to_vec()).0.unwrap_err();
            assert!(!err.contains("private input"));
        }
        assert!(run("200 OK", vec![b'x'; 1_048_577]).0.is_err());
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
