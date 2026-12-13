//! AI 能力：主流大模型 API 适配、设置持久化、对话请求与节点图指令解析。
//!
//! 支持三类协议：
//! - OpenAI 兼容（OpenAI、DeepSeek、Moonshot、智谱、通义千问、OpenRouter、硅基流动、Ollama 等）
//! - Anthropic Messages（Claude）
//! - Google Gemini generateContent
//!
//! AI 回复中的 ```json 代码块会被解析成节点图指令（见 [`AiAction`]），由编辑器应用到流程图。

#![allow(dead_code)]

use crate::model::{Graph, NODE_WIDTH, NodeKind, TargetFinderMode, ValueType};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};

pub const SETTINGS_VERSION: u32 = 1;

/// 支持的 API 协议。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiProtocol {
    OpenAi,
    Anthropic,
    Gemini,
}

impl ApiProtocol {
    pub fn label(self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI 兼容",
            Self::Anthropic => "Anthropic Messages",
            Self::Gemini => "Google Gemini",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "openai" | "open_ai" | "compatible" => Some(Self::OpenAi),
            "anthropic" | "claude" => Some(Self::Anthropic),
            "gemini" | "google" => Some(Self::Gemini),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
        }
    }
}

/// 一个内置的 API 提供商预设。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderPreset {
    pub id: &'static str,
    pub name: &'static str,
    pub protocol: ApiProtocol,
    pub base_url: &'static str,
    pub model: &'static str,
    pub note: &'static str,
}

/// 内置主流 API 提供商。
pub fn provider_presets() -> &'static [ProviderPreset] {
    &[
        ProviderPreset {
            id: "deepseek",
            name: "DeepSeek",
            protocol: ApiProtocol::OpenAi,
            base_url: "https://api.deepseek.com/v1",
            model: "deepseek-chat",
            note: "国内直连，OpenAI 兼容",
        },
        ProviderPreset {
            id: "qwen",
            name: "通义千问",
            protocol: ApiProtocol::OpenAi,
            base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
            model: "qwen-plus",
            note: "阿里云 DashScope 兼容模式",
        },
        ProviderPreset {
            id: "moonshot",
            name: "Moonshot Kimi",
            protocol: ApiProtocol::OpenAi,
            base_url: "https://api.moonshot.cn/v1",
            model: "moonshot-v1-32k",
            note: "月之暗面",
        },
        ProviderPreset {
            id: "zhipu",
            name: "智谱 GLM",
            protocol: ApiProtocol::OpenAi,
            base_url: "https://open.bigmodel.cn/api/paas/v4",
            model: "glm-4-flash",
            note: "智谱开放平台",
        },
        ProviderPreset {
            id: "openai",
            name: "OpenAI",
            protocol: ApiProtocol::OpenAi,
            base_url: "https://api.openai.com/v1",
            model: "gpt-4o-mini",
            note: "官方 OpenAI",
        },
        ProviderPreset {
            id: "openrouter",
            name: "OpenRouter",
            protocol: ApiProtocol::OpenAi,
            base_url: "https://openrouter.ai/api/v1",
            model: "openai/gpt-4o-mini",
            note: "聚合多家模型",
        },
        ProviderPreset {
            id: "siliconflow",
            name: "硅基流动",
            protocol: ApiProtocol::OpenAi,
            base_url: "https://api.siliconflow.cn/v1",
            model: "deepseek-ai/DeepSeek-V3",
            note: "国内聚合平台",
        },
        ProviderPreset {
            id: "anthropic",
            name: "Anthropic Claude",
            protocol: ApiProtocol::Anthropic,
            base_url: "https://api.anthropic.com/v1",
            model: "claude-sonnet-4-20250514",
            note: "官方 Messages API",
        },
        ProviderPreset {
            id: "gemini",
            name: "Google Gemini",
            protocol: ApiProtocol::Gemini,
            base_url: "https://generativelanguage.googleapis.com/v1beta",
            model: "gemini-2.0-flash",
            note: "Google AI Studio",
        },
        ProviderPreset {
            id: "ollama",
            name: "Ollama 本地",
            protocol: ApiProtocol::OpenAi,
            base_url: "http://127.0.0.1:11434/v1",
            model: "llama3.1",
            note: "本机模型，无需 Key",
        },
        ProviderPreset {
            id: "custom",
            name: "自定义",
            protocol: ApiProtocol::OpenAi,
            base_url: "https://api.openai.com/v1",
            model: "gpt-4o-mini",
            note: "任意 OpenAI 兼容服务",
        },
    ]
}

pub fn find_preset(id: &str) -> Option<&'static ProviderPreset> {
    provider_presets().iter().find(|preset| preset.id == id)
}

/// AI 设置，保存为 JSON（`%APPDATA%/HackStudio/ai-settings.json`）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AiSettings {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default = "default_provider")]
    pub provider_id: String,
    #[serde(default = "default_protocol")]
    pub protocol: ApiProtocol,
    #[serde(default = "default_base_url")]
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_model")]
    pub model: String,
    #[serde(default = "default_temperature")]
    pub temperature: f32,
    #[serde(default = "default_max_tokens")]
    pub max_tokens: u32,
    /// 追加到系统提示词后面的自定义要求。
    #[serde(default)]
    pub system_prompt: String,
    #[serde(default = "default_auto_apply")]
    pub auto_apply: bool,
}

fn default_version() -> u32 {
    SETTINGS_VERSION
}
fn default_provider() -> String {
    "deepseek".to_owned()
}
fn default_protocol() -> ApiProtocol {
    ApiProtocol::OpenAi
}
fn default_base_url() -> String {
    "https://api.deepseek.com/v1".to_owned()
}
fn default_model() -> String {
    "deepseek-chat".to_owned()
}
fn default_temperature() -> f32 {
    0.6
}
fn default_max_tokens() -> u32 {
    2048
}
fn default_auto_apply() -> bool {
    true
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            version: SETTINGS_VERSION,
            provider_id: default_provider(),
            protocol: default_protocol(),
            base_url: default_base_url(),
            api_key: String::new(),
            model: default_model(),
            temperature: default_temperature(),
            max_tokens: default_max_tokens(),
            system_prompt: String::new(),
            auto_apply: true,
        }
    }
}

impl AiSettings {
    pub fn settings_path() -> PathBuf {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        base.join("HackStudio").join("ai-settings.json")
    }

    pub fn load() -> Self {
        let path = Self::settings_path();
        let Ok(bytes) = std::fs::read(&path) else {
            return Self::default();
        };
        serde_json::from_slice::<Self>(&bytes).unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::settings_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("创建配置目录失败：{error}"))?;
        }
        let bytes =
            serde_json::to_vec_pretty(self).map_err(|error| format!("序列化设置失败：{error}"))?;
        std::fs::write(&path, bytes).map_err(|error| format!("写入设置失败：{error}"))
    }

    pub fn apply_preset(&mut self, id: &str) -> bool {
        let Some(preset) = find_preset(id) else {
            return false;
        };
        self.provider_id = preset.id.to_owned();
        self.protocol = preset.protocol;
        self.base_url = preset.base_url.to_owned();
        self.model = preset.model.to_owned();
        true
    }

    /// 当前配置是否可用于发起请求。
    pub fn is_configured(&self) -> bool {
        let local = self.base_url.contains("127.0.0.1") || self.base_url.contains("localhost");
        (!self.api_key.trim().is_empty() || local)
            && !self.base_url.trim().is_empty()
            && !self.model.trim().is_empty()
    }

    pub fn display_name(&self) -> String {
        find_preset(&self.provider_id)
            .map(|preset| preset.name.to_owned())
            .unwrap_or_else(|| self.protocol.label().to_owned())
    }

    fn endpoint(&self) -> Result<String, String> {
        let base = self.base_url.trim().trim_end_matches('/');
        if base.is_empty() {
            return Err("Base URL 不能为空".to_owned());
        }
        Ok(match self.protocol {
            ApiProtocol::OpenAi => format!("{base}/chat/completions"),
            ApiProtocol::Anthropic => format!("{base}/messages"),
            ApiProtocol::Gemini => format!(
                "{base}/models/{}:generateContent",
                self.model.trim().trim_start_matches("models/")
            ),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: Role,
    pub text: String,
}

impl ChatMessage {
    pub fn user(text: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            text: text.into(),
        }
    }

    pub fn assistant(text: impl Into<String>) -> Self {
        Self {
            role: Role::Assistant,
            text: text.into(),
        }
    }
}

/// 后台请求句柄：工作线程执行完把结果发回来，界面侧轮询即可。
pub struct AiJob {
    receiver: Receiver<Result<String, String>>,
}

impl AiJob {
    pub fn try_take(&self) -> Option<Result<String, String>> {
        match self.receiver.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("AI 请求线程异常结束".to_owned())),
        }
    }
}

fn spawn_job<F>(worker: F) -> AiJob
where
    F: FnOnce() -> Result<String, String> + Send + 'static,
{
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let result = worker();
        let _ = sender.send(result);
    });
    AiJob { receiver }
}

/// 发起一次对话请求（后台线程）。
pub fn start_chat(
    settings: AiSettings,
    history: Vec<ChatMessage>,
    user_text: String,
    graph: Graph,
    selected: Option<u64>,
) -> AiJob {
    spawn_job(move || complete(&settings, &history, &user_text, &graph, selected))
}

/// 测试连接：发一条最短的问候，验证 Key/BaseURL/模型是否可用。
pub fn start_test(settings: AiSettings) -> AiJob {
    spawn_job(move || test_connection(&settings))
}

fn test_connection(settings: &AiSettings) -> Result<String, String> {
    if !settings.is_configured() {
        return Err("请先在 AI 设置中填写 Base URL、模型和 API Key".to_owned());
    }
    request_completion(
        settings,
        "Reply with OK.",
        &[ChatMessage::user("这是一次连接测试，请只回复两个字符：OK")],
    )
}

/// 同步执行一次对话补全（内部使用，也在测试连接里调用）。
pub fn complete(
    settings: &AiSettings,
    history: &[ChatMessage],
    user_text: &str,
    graph: &Graph,
    selected: Option<u64>,
) -> Result<String, String> {
    if !settings.is_configured() {
        return Err("请先在 AI 设置中填写 Base URL、模型和 API Key".to_owned());
    }
    let system = build_system_prompt(settings, graph, selected);
    let messages = normalize_history(history)
        .into_iter()
        .chain(std::iter::once(ChatMessage::user(user_text)))
        .collect::<Vec<_>>();
    request_completion(settings, &system, &messages)
}

fn normalize_history(history: &[ChatMessage]) -> Vec<ChatMessage> {
    let limit = 16;
    let start = history.len().saturating_sub(limit);
    history[start..]
        .iter()
        .filter(|message| !message.text.trim().is_empty())
        .cloned()
        .collect()
}

fn request_completion(
    settings: &AiSettings,
    system: &str,
    messages: &[ChatMessage],
) -> Result<String, String> {
    let url = settings.endpoint()?;
    let (headers, body) = build_request(settings, system, messages)?;
    let response = crate::ai_http::post_json(&url, &headers, &body)?;
    if (200..300).contains(&response.status) {
        return parse_response(settings.protocol, &response.body);
    }
    // 部分新模型（o1/o3/gpt-5 等）不接受 temperature/max_tokens，去掉后重试一次。
    if response.status == 400
        && (response.body.contains("temperature") || response.body.contains("max_tokens"))
        && settings.protocol == ApiProtocol::OpenAi
    {
        let (headers, body) = build_request_minimal(settings, system, messages)?;
        let retry = crate::ai_http::post_json(&url, &headers, &body)?;
        if (200..300).contains(&retry.status) {
            return parse_response(settings.protocol, &retry.body);
        }
        return Err(format_http_error(retry.status, &retry.body));
    }
    Err(format_http_error(response.status, &response.body))
}

fn format_http_error(status: u16, body: &str) -> String {
    let message = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|value| {
            value
                .pointer("/error/message")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| body.chars().take(400).collect());
    format!("API 返回 HTTP {status}：{message}")
}

fn build_request(
    settings: &AiSettings,
    system: &str,
    messages: &[ChatMessage],
) -> Result<(Vec<(String, String)>, String), String> {
    match settings.protocol {
        ApiProtocol::OpenAi => {
            let mut chat = vec![json!({"role": "system", "content": system})];
            for message in messages {
                chat.push(json!({
                    "role": match message.role { Role::User => "user", Role::Assistant => "assistant" },
                    "content": message.text,
                }));
            }
            let body = json!({
                "model": settings.model.trim(),
                "messages": chat,
                "temperature": settings.temperature.clamp(0.0, 2.0),
                "max_tokens": settings.max_tokens.clamp(16, 32768),
                "stream": false,
            });
            let headers = vec![
                ("Content-Type".to_owned(), "application/json".to_owned()),
                ("Accept".to_owned(), "application/json".to_owned()),
                ("Accept-Encoding".to_owned(), "identity".to_owned()),
                (
                    "Authorization".to_owned(),
                    format!("Bearer {}", settings.api_key.trim()),
                ),
            ];
            Ok((headers, body.to_string()))
        }
        ApiProtocol::Anthropic => {
            let mut chat = Vec::new();
            for message in messages {
                chat.push(json!({
                    "role": match message.role { Role::User => "user", Role::Assistant => "assistant" },
                    "content": message.text,
                }));
            }
            let body = json!({
                "model": settings.model.trim(),
                "max_tokens": settings.max_tokens.clamp(16, 8192),
                "temperature": settings.temperature.clamp(0.0, 1.0),
                "system": system,
                "messages": chat,
            });
            let headers = vec![
                ("Content-Type".to_owned(), "application/json".to_owned()),
                ("Accept".to_owned(), "application/json".to_owned()),
                ("Accept-Encoding".to_owned(), "identity".to_owned()),
                ("x-api-key".to_owned(), settings.api_key.trim().to_owned()),
                ("anthropic-version".to_owned(), "2023-06-01".to_owned()),
            ];
            Ok((headers, body.to_string()))
        }
        ApiProtocol::Gemini => {
            let mut contents = Vec::new();
            for message in messages {
                contents.push(json!({
                    "role": match message.role { Role::User => "user", Role::Assistant => "model" },
                    "parts": [{"text": message.text}],
                }));
            }
            let body = json!({
                "systemInstruction": {"parts": [{"text": system}]},
                "contents": contents,
                "generationConfig": {
                    "temperature": settings.temperature.clamp(0.0, 2.0),
                    "maxOutputTokens": settings.max_tokens.clamp(16, 8192),
                },
            });
            let headers = vec![
                ("Content-Type".to_owned(), "application/json".to_owned()),
                ("Accept".to_owned(), "application/json".to_owned()),
                ("Accept-Encoding".to_owned(), "identity".to_owned()),
                (
                    "x-goog-api-key".to_owned(),
                    settings.api_key.trim().to_owned(),
                ),
            ];
            Ok((headers, body.to_string()))
        }
    }
}

fn build_request_minimal(
    settings: &AiSettings,
    system: &str,
    messages: &[ChatMessage],
) -> Result<(Vec<(String, String)>, String), String> {
    let mut chat = vec![json!({"role": "system", "content": system})];
    for message in messages {
        chat.push(json!({
            "role": match message.role { Role::User => "user", Role::Assistant => "assistant" },
            "content": message.text,
        }));
    }
    let body = json!({
        "model": settings.model.trim(),
        "messages": chat,
        "stream": false,
    });
    let headers = vec![
        ("Content-Type".to_owned(), "application/json".to_owned()),
        ("Accept".to_owned(), "application/json".to_owned()),
        ("Accept-Encoding".to_owned(), "identity".to_owned()),
        (
            "Authorization".to_owned(),
            format!("Bearer {}", settings.api_key.trim()),
        ),
    ];
    Ok((headers, body.to_string()))
}

fn parse_response(protocol: ApiProtocol, body: &str) -> Result<String, String> {
    let value: Value =
        serde_json::from_str(body).map_err(|error| format!("解析 API 响应失败：{error}"))?;
    let text = match protocol {
        ApiProtocol::OpenAi => openai_text(&value),
        ApiProtocol::Anthropic => anthropic_text(&value),
        ApiProtocol::Gemini => gemini_text(&value),
    };
    if text.trim().is_empty() {
        return Err(format!(
            "API 响应中没有文本内容：{}",
            body.chars().take(400).collect::<String>()
        ));
    }
    Ok(text)
}

fn openai_text(value: &Value) -> String {
    if let Some(content) = value.pointer("/choices/0/message/content") {
        if let Some(text) = content.as_str() {
            return text.to_owned();
        }
        if let Some(parts) = content.as_array() {
            return parts
                .iter()
                .filter_map(|part| {
                    part.get("text")
                        .and_then(Value::as_str)
                        .or_else(|| part.as_str())
                })
                .collect::<Vec<_>>()
                .join("");
        }
    }
    if let Some(text) = value.pointer("/choices/0/text").and_then(Value::as_str) {
        return text.to_owned();
    }
    if let Some(text) = value
        .pointer("/choices/0/message/reasoning_content")
        .and_then(Value::as_str)
    {
        return text.to_owned();
    }
    String::new()
}

fn anthropic_text(value: &Value) -> String {
    value
        .pointer("/content")
        .and_then(Value::as_array)
        .map(|parts| {
            parts
                .iter()
                .filter(|part| part.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|part| part.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default()
}

fn gemini_text(value: &Value) -> String {
    value
        .pointer("/candidates/0/content/parts")
        .and_then(Value::as_array)
        .map(|parts| {
            parts
                .iter()
                .filter_map(|part| part.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default()
}

/// 系统提示词：节点图 schema + 指令协议 + 当前流程快照。
pub fn build_system_prompt(settings: &AiSettings, graph: &Graph, selected: Option<u64>) -> String {
    let mut prompt = String::new();
    prompt.push_str(
        "你是 HackStudio 工作区内置的 AI 助手。HackStudio 是一个 Windows 内存读取与 GPU 叠加绘制工具，\
用户通过节点图搭建流程：开始 → 查找进程 → 获取模块 → 读取/写入内存链 → 在屏幕上绘制方框/矩形/线条/曲线/圆形/文字/图片/准星。\n\n\
你的职责：\n\
1. 用简洁中文回答用户关于内存、偏移链、绘制节点的问题；\n\
2. 帮用户搭建、修改、整理节点图，或自动化完成整套工作流；\n\
3. 需要改动节点图时，先给用户一两句说明，然后在回复最后输出一个 ```json 代码块表达改动指令。\n\n",
    );
    prompt.push_str(NODE_SCHEMA_PROMPT);
    prompt.push_str(
        "\n指令协议（必须是合法 JSON，放在 ```json 代码块里）：\n\
{\"commands\": [ ... ]}\n\
可用指令：\n\
- {\"op\":\"clear\"} 清空当前流程（保留开始节点由程序处理）\n\
- {\"op\":\"set_name\", \"name\":\"流程名\"}\n\
- {\"op\":\"add_node\", \"key\":\"p1\", \"kind\":\"process\", \"props\":{...}} 新增节点，key 是本次指令内的临时引用名，可省略 pos，省略后由界面自动排版\n\
- {\"op\":\"update_node\", \"key\":\"p1\", \"props\":{...}} 修改已有节点参数（key 可以是本次新增的 key，也可以是现有节点 id，如 \"4\"）\n\
- {\"op\":\"remove_node\", \"key\":\"4\"} 删除节点\n\
- {\"op\":\"connect\", \"from\":\"p1\", \"output\":\"process\", \"to\":\"m1\", \"input\":\"process\"} 建立连线\n\
- {\"op\":\"layout\"} 自动整理排版\n\
- {\"op\":\"fit\"} 画布适应全部节点\n\
- {\"op\":\"run\"} / {\"op\":\"stop\"} 启动/停止流程\n\n\
示例（搭建一个透视流程）：\n\
```json\n\
{\"commands\":[\n\
  {\"op\":\"clear\"},\n\
  {\"op\":\"add_node\",\"key\":\"p\",\"kind\":\"process\",\"props\":{\"name\":\"game.exe\"}},\n\
  {\"op\":\"add_node\",\"key\":\"m\",\"kind\":\"module\",\"props\":{\"module\":\"server.dll\"}},\n\
  {\"op\":\"add_node\",\"key\":\"r\",\"kind\":\"read_memory\",\"props\":{\"address\":\"0x70A478\",\"offsets\":\"0x164, 0x220\",\"size\":12,\"value_type\":\"f32\"}},\n\
  {\"op\":\"add_node\",\"key\":\"b\",\"kind\":\"box_overlay\",\"props\":{\"x\":42,\"y\":24,\"width\":16,\"height\":44,\"color\":\"#78B5FF\"}},\n\
  {\"op\":\"connect\",\"from\":\"p\",\"output\":\"next\",\"to\":\"m\",\"input\":\"flow\"},\n\
  {\"op\":\"connect\",\"from\":\"p\",\"output\":\"process\",\"to\":\"m\",\"input\":\"process\"},\n\
  {\"op\":\"connect\",\"from\":\"m\",\"output\":\"next\",\"to\":\"r\",\"input\":\"flow\"},\n\
  {\"op\":\"connect\",\"from\":\"m\",\"output\":\"base\",\"to\":\"r\",\"input\":\"base\"},\n\
  {\"op\":\"connect\",\"from\":\"r\",\"output\":\"next\",\"to\":\"b\",\"input\":\"flow\"},\n\
  {\"op\":\"connect\",\"from\":\"r\",\"output\":\"value\",\"to\":\"b\",\"input\":\"value\"},\n\
  {\"op\":\"layout\"}\n\
]}\n\
```\n\
注意：\n\
- 只描述改动，不要臆造不存在的节点 id；现有节点 id 见下方流程快照。\n\
- 颜色用 \"#RRGGBB\" 或 \"#AARRGGBB\"；坐标、尺寸、半径都是屏幕百分比（0~100）。\n\
- 只有用户明确要求运行/自动化时才输出 run，否则不要自动运行。\n\
- 若用户只是提问，commands 可以为空数组。\n\n",
    );
    // Large candidate lists are local search data. The assistant only needs the applied path.
    let mut snapshot = graph.clone();
    for node in &mut snapshot.nodes {
        if let NodeKind::BaseFinder { settings } = &mut node.kind {
            settings.paths = std::sync::Arc::new(
                settings
                    .applied
                    .and_then(|i| settings.paths.get(i).cloned())
                    .into_iter()
                    .collect(),
            );
            settings.applied = (!settings.paths.is_empty()).then_some(0);
            settings.cursor = 0;
        }
    }
    let graph_json = serde_json::to_string(&snapshot).unwrap_or_else(|_| "{}".to_owned());
    prompt.push_str("当前流程快照（JSON）：\n");
    prompt.push_str(&graph_json);
    prompt.push('\n');
    if let Some(id) = selected {
        prompt.push_str(&format!("用户当前选中的节点 id：{id}\n"));
    }
    if !settings.system_prompt.trim().is_empty() {
        prompt.push_str("\n用户自定义要求：\n");
        prompt.push_str(settings.system_prompt.trim());
        prompt.push('\n');
    }
    prompt
}

/// 节点类型说明（系统提示词用，和 `crate::model::NodeKind` 保持一致）。
pub const NODE_SCHEMA_PROMPT: &str = "\
可用节点类型（kind）与 props：\n\
- start：开始节点，无 props。\n\
- loop：持续循环控制节点，无 props。输入 flow；输出 next，不放多个分支。\n\
- flow_dispatch：流程分发 {\"outputs\":4}，输出数量可在界面添加或减少。输入 flow；按输出 1、2、3…依次执行各分支。\n\
- result_dispatch：结果分发 {\"outputs\":4}，输出数量可在界面添加或减少。输入 result；输出 result、result_2、result_3…，都透传同一个结果。\n\
- constant：常量输出 {\"value_type\":\"f32\",\"count\":3,\"value\":\"1.0,2.0,3.0\"}。无输入；按所选数值类型和数量编码固定值，从 value 输出。\n\
- process：查找进程 {\"name\":\"进程名.exe\"}。输入 flow，输出 next、process。\n\
- game_window：获取游戏窗口，无 props。输入 flow、process；输出 next、window。window 包含客户端位置、宽高和桌面尺寸。\n\
- handle_dispatch：句柄分发 {\"outputs\":4}，输出数量可在界面添加或减少。输入 process；输出 process、process_2、process_3…，都透传同一个句柄。\n\
- base_finder：找基址 {\"address\":\"0x0\",\"max_depth\":3,\"max_offset\":\"0x400\"}。输入 flow、process，输出 next、base。查找完成后在指针列表选择并采用路径。重新扫描列表只过滤已有路径，可按地址、数值、可访问性、基址范围和首尾偏移复筛，支持延时、重复及撤销。扫描器记住数据类型，“仅保留可访问”只提供过滤零值和重复扫描。base 可接坐标或矩阵查找节点的 base，替代原绝对地址和偏移，或接 read_memory 的 base（地址 0，偏移留空）。\n\
- module：获取模块基址 {\"module\":\"模块名.dll\"}。输入 flow、process，输出 next、base。\n\
- read_memory：读取内存链 {\"address\":\"0x70A478\",\"offsets\":\"0x164, 0x220\",\"size\":12,\"value_type\":\"f32\"}。\
输入 flow、base，输出 next、value。value_type 可用 u8/u16/u32/u64/f32/f64/bytes。\n\
- matrix_finder：相机矩阵查找 {\"address\":\"0x0\",\"offsets\":\"\"}。输入 flow、handle、camera，输出 matrix。camera 可来自 self_finder、读取内存链或结果分发。点击后等待下一步，未知单浮点扫描后由用户松 + 筛变化、松 - 筛未变化；下一步生成候选，移动稳定后再下一步逐区域验证。下一步统一为按住小键盘 / 再松 *，上一步为按住 * 再松 /；四键 / * - + 同按重新开始。顶部显示步骤，底部显示当前按键，无语音讲解，按键有短提示音。候选数量无固定门槛。\n\
- target_finder：找目标坐标 {\"address\":\"0x0\",\"offsets\":\"\",\"mode\":\"trail\",\"radius\":500,\"center_range\":50}。输入 flow、handle、camera、matrix，输出 value 三个 f32 XYZ。先待命，用户下一步后扫描全部未知单浮点，自动进入框选。用松 + 记录和松 - 撤销轨迹点；下一步按多边形及对角线中心半径筛选，排除自身地址。列表按 Z 从低到高排序，自动进入分半筛选，此时不逐条切换。分半操作：按住 / 再松 - 锁/解上半，按住 / 再松 + 锁/解下半，按住 * 再松 - 移上半，按住 * 再松 + 移下半；只允许锁定一半，切换先解锁，锁定保存当时 XYZ 的 12 字节并持续写回。下一步进入选择，再下一步确认；上一步返回，四键重启。候选数量不限，手动进入逐条选择。\n\
- self_finder：找自身坐标 {\"address\":\"0x0\",\"offsets\":\"\"}。输入 flow、handle，输出 value 三个 f32 XYZ，可连接 matrix_finder 和 target_finder 的 camera。点击待命，下一步扫描全部未知单浮点，扫描完成自动进入 Z 过滤：松 + 增加、松 - 减少、松 / 无变化、松 * 有变化。用户自行决定下一步进入互斥分半锁定与排除，按键与 target_finder 相同，锁定只写回 Z 的 4 字节，可跳跃确认。分半保留数量向上补成偶数，例如 9 或 11 条保留 6 条。之后下一步选择，松 +/- 切换，下一步确认。默认输出起点为所选 Z 地址减 8 字节，地址和偏移链可手动编辑。支持上一步、四键重启和短提示音。\n\
- world_to_screen：世界坐标转屏幕 {\"width\":50,\"height\":100}。输入 flow、world、matrix、window；输出 next、value。\
value 为方框 X、Y、宽、高对应的屏幕百分比，可直接连接 box_overlay 的 value。\n\
- write_memory：写入内存链 {\"address\":\"0x70A478\",\"offsets\":\"0x164\",\"value_type\":\"u32\",\"value\":\"100\"}。\
输入 flow、base，输出 next。\n\
- box_overlay：绘制方框 {\"x\":42,\"y\":24,\"width\":16,\"height\":44,\"color\":\"#78B5FF\"}。输入 flow、value（可选，接读取结果动态驱动）。\n\
- fill_rect：绘制填充矩形 {\"x\":40,\"y\":20,\"width\":20,\"height\":50,\"color\":\"#78B5FF\"}。输入 flow。\n\
- line：绘制线条 {\"x1\":10,\"y1\":10,\"x2\":90,\"y2\":90,\"thickness\":2,\"color\":\"#FF5A5A\"}。输入 flow。\n\
- curve：绘制曲线 {\"points\":\"10,80;30,20;70,20;90,80\",\"thickness\":2,\"color\":\"#59C98E\"}。输入 flow。\n\
- circle：绘制圆形 {\"x\":50,\"y\":50,\"radius\":10,\"filled\":false,\"color\":\"#FFD34D\"}。输入 flow。\n\
- text：绘制文字 {\"x\":42,\"y\":20,\"size\":18,\"text\":\"敌人\",\"color\":\"#FFFFFF\"}。输入 flow。\n\
- image：绘制图片 {\"x\":40,\"y\":20,\"width\":20,\"height\":20,\"path\":\"C:\\\\img\\\\logo.png\",\"alpha\":100}。输入 flow。\n\
- crosshair：绘制准星 {\"size\":18,\"color\":\"#59C98E\"}。输入 flow。\n\
- group：分组备注 {\"title\":\"目标读取\",\"width\":760,\"height\":520,\"color\":\"#7E8CE0\"}，拖动标题栏移动组内节点，拖动右下角调整宽高，框内连线可直接点选。\n\
- comment：画布注释 {\"text\":\"说明文字\"}，不参与运行。\n\
端口：flow 输入名为 flow；第一个流程输出名为 next，后续为 next_2、next_3…。句柄输入/输出：第一个叫 process，后续为 process_2、process_3…。窗口输入/输出都叫 window；基址输入/输出都叫 base；普通数值输入/输出都叫 value。matrix_finder 的输入为 handle、camera，输出为 matrix；world_to_screen 的数值输入为 world、matrix。\n";

/// AI 指令应用到流程图后的结果。
#[derive(Debug, Default)]
pub struct AppliedActions {
    pub applied: usize,
    pub errors: Vec<String>,
    pub added: Vec<u64>,
}

/// 把 AI 指令写入流程图（纯数据操作，便于测试）；排版、运行由界面处理。
pub fn apply_actions_to_graph(graph: &mut Graph, actions: &[AiAction]) -> AppliedActions {
    let mut result = AppliedActions::default();
    let mut keys = std::collections::HashMap::<String, u64>::new();
    let mut added_any = false;
    let mut explicit_positions = false;

    for action in actions {
        match action {
            AiAction::Clear => {
                *graph = Graph::new();
                keys.clear();
                result.applied += 1;
            }
            AiAction::SetName(name) => {
                graph.name = name.clone();
                result.applied += 1;
            }
            AiAction::AddNode { key, kind, x, y } => {
                let (px, py) = match (x, y) {
                    (Some(x), Some(y)) => {
                        explicit_positions = true;
                        (*x, *y)
                    }
                    _ => (0.0, 0.0),
                };
                let id = graph.add_node(kind.clone(), px, py);
                keys.insert(key.clone(), id);
                result.added.push(id);
                added_any = true;
                result.applied += 1;
            }
            AiAction::UpdateNode { key, props } => {
                let Some(id) = resolve_key(graph, &keys, key) else {
                    result.errors.push(format!("找不到节点 {key}"));
                    continue;
                };
                let Some(node) = graph.node_mut(id) else {
                    result.errors.push(format!("找不到节点 {key}"));
                    continue;
                };
                match apply_node_props(&mut node.kind, props) {
                    Ok(()) => result.applied += 1,
                    Err(error) => result.errors.push(error),
                }
            }
            AiAction::RemoveNode { key } => {
                let Some(id) = resolve_key(graph, &keys, key) else {
                    result.errors.push(format!("找不到节点 {key}"));
                    continue;
                };
                if graph.remove_node(id) {
                    result.applied += 1;
                } else {
                    result.errors.push(format!("节点 {key} 不能删除"));
                }
            }
            AiAction::Connect {
                from,
                output,
                to,
                input,
            } => {
                let Some(from_id) = resolve_key(graph, &keys, from) else {
                    result.errors.push(format!("找不到连线源节点 {from}"));
                    continue;
                };
                let Some(to_id) = resolve_key(graph, &keys, to) else {
                    result.errors.push(format!("找不到连线目标节点 {to}"));
                    continue;
                };
                let output_ok = graph
                    .node(from_id)
                    .and_then(|node| {
                        node.kind
                            .outputs()
                            .into_iter()
                            .find(|port| port.name.as_ref() == output.as_str())
                    })
                    .is_some();
                let input_ok = graph
                    .node(to_id)
                    .and_then(|node| {
                        node.kind
                            .inputs()
                            .into_iter()
                            .find(|port| port.name.as_ref() == input.as_str())
                    })
                    .is_some();
                if !output_ok || !input_ok {
                    result
                        .errors
                        .push(format!("连线端口无效：{from}.{output} → {to}.{input}"));
                    continue;
                }
                graph.edges.retain(|edge| {
                    !(edge.from == from_id && edge.output == *output)
                        && !(edge.to == to_id && edge.input == *input)
                });
                graph.edges.push(crate::model::Edge {
                    from: from_id,
                    output: output.clone(),
                    to: to_id,
                    input: input.clone(),
                });
                result.applied += 1;
            }
            AiAction::Layout => {
                auto_layout(graph);
                result.applied += 1;
            }
            AiAction::Fit | AiAction::Run | AiAction::Stop => {}
        }
    }

    if added_any && !explicit_positions {
        auto_layout(graph);
    }
    if let Err(error) = graph.validate() {
        result.errors.push(format!("流程校验失败：{error}"));
    }
    result
}

fn resolve_key(
    graph: &Graph,
    keys: &std::collections::HashMap<String, u64>,
    key: &str,
) -> Option<u64> {
    if let Some(id) = keys.get(key) {
        return Some(*id);
    }
    let parsed = key.trim().parse::<u64>().ok()?;
    graph.node(parsed).map(|node| node.id)
}

/// 从 AI 回复里解析出可展示文本和节点图指令。
#[derive(Clone, Debug, Default)]
pub struct AiReply {
    pub text: String,
    pub actions: Vec<AiAction>,
}

/// 一条可应用到流程图的指令。
#[derive(Clone, Debug)]
pub enum AiAction {
    Clear,
    SetName(String),
    AddNode {
        key: String,
        kind: NodeKind,
        x: Option<f32>,
        y: Option<f32>,
    },
    UpdateNode {
        key: String,
        props: Value,
    },
    RemoveNode {
        key: String,
    },
    Connect {
        from: String,
        output: String,
        to: String,
        input: String,
    },
    Layout,
    Fit,
    Run,
    Stop,
}

pub fn parse_reply(raw: &str) -> AiReply {
    let blocks = extract_json_blocks(raw);
    let mut visible = raw.to_owned();
    let mut actions = Vec::new();
    let mut reply_text: Option<String> = None;
    for block in &blocks {
        let Some(value) = serde_json::from_str::<Value>(block).ok() else {
            continue;
        };
        if !(value.is_object() || value.is_array()) {
            continue;
        }
        visible = visible.replace(block, "");
        if let Some(Value::Array(commands)) = value.get("commands").cloned() {
            actions = parse_commands(&commands);
        } else if value.as_array().is_some() {
            actions = parse_commands(value.as_array().unwrap());
        }
        if let Some(text) = value.get("reply").and_then(Value::as_str) {
            if !text.trim().is_empty() {
                reply_text = Some(text.to_owned());
            }
        }
    }
    let cleaned = clean_visible_text(&visible);
    let text = reply_text.unwrap_or(cleaned);
    AiReply { text, actions }
}

fn extract_json_blocks(raw: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut current: Option<String> = None;
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed
            .strip_prefix("```json")
            .or_else(|| trimmed.strip_prefix("```JSON"))
        {
            current = Some(rest.trim().to_owned());
            if current.as_deref() == Some("") {
                current = Some(String::new());
            }
            if trimmed.ends_with("```") && trimmed.len() > 7 {
                let inner = trimmed
                    .trim_start_matches("```json")
                    .trim_start_matches("```JSON")
                    .trim_end_matches("```")
                    .trim()
                    .to_owned();
                blocks.push(inner);
                current = None;
            }
            continue;
        }
        if let Some(content) = current.as_mut() {
            if trimmed == "```" {
                blocks.push(std::mem::take(content));
                current = None;
            } else {
                content.push_str(line);
                content.push('\n');
            }
        }
    }
    blocks
        .into_iter()
        .filter(|block| !block.trim().is_empty())
        .collect()
}

fn clean_visible_text(text: &str) -> String {
    text.lines()
        .filter(|line| !line.trim().starts_with("```"))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

fn parse_commands(commands: &[Value]) -> Vec<AiAction> {
    let mut actions = Vec::new();
    for command in commands {
        let Some(op) = command.get("op").and_then(Value::as_str) else {
            continue;
        };
        match op.trim().to_ascii_lowercase().as_str() {
            "clear" => actions.push(AiAction::Clear),
            "set_name" | "rename" => {
                if let Some(name) = command.get("name").and_then(Value::as_str) {
                    actions.push(AiAction::SetName(name.to_owned()));
                }
            }
            "add_node" | "add" => {
                let kind_name = command
                    .get("kind")
                    .or_else(|| command.get("type"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let props = command.get("props").cloned().unwrap_or(Value::Null);
                let key = command
                    .get("key")
                    .or_else(|| command.get("id"))
                    .and_then(|value| match value {
                        Value::String(text) => Some(text.clone()),
                        Value::Number(number) => Some(number.to_string()),
                        _ => None,
                    })
                    .unwrap_or_else(|| format!("auto{}", actions.len()));
                let (x, y) = parse_position(command);
                match node_kind_from_ai(kind_name, &props) {
                    Ok(kind) => actions.push(AiAction::AddNode { key, kind, x, y }),
                    Err(_) => continue,
                }
            }
            "update_node" | "update" => {
                let Some(key) = command_key(command) else {
                    continue;
                };
                let props = command.get("props").cloned().unwrap_or(Value::Null);
                actions.push(AiAction::UpdateNode { key, props });
            }
            "remove_node" | "remove" | "delete_node" | "delete" => {
                if let Some(key) = command_key(command) {
                    actions.push(AiAction::RemoveNode { key });
                }
            }
            "connect" | "add_edge" | "link" => {
                let from = command
                    .pointer("/from/node")
                    .or_else(|| command.get("from"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let to = command
                    .pointer("/to/node")
                    .or_else(|| command.get("to"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let output = command
                    .pointer("/from/port")
                    .or_else(|| command.get("output"))
                    .and_then(Value::as_str)
                    .unwrap_or("next")
                    .to_owned();
                let input = command
                    .pointer("/to/port")
                    .or_else(|| command.get("input"))
                    .and_then(Value::as_str)
                    .unwrap_or("flow")
                    .to_owned();
                if !from.is_empty() && !to.is_empty() {
                    actions.push(AiAction::Connect {
                        from,
                        output,
                        to,
                        input,
                    });
                }
            }
            "layout" | "arrange" => actions.push(AiAction::Layout),
            "fit" | "fit_view" => actions.push(AiAction::Fit),
            "run" | "start" => actions.push(AiAction::Run),
            "stop" => actions.push(AiAction::Stop),
            _ => {}
        }
    }
    actions
}

fn command_key(command: &Value) -> Option<String> {
    command
        .get("key")
        .or_else(|| command.get("id"))
        .or_else(|| command.get("node"))
        .and_then(|value| match value {
            Value::String(text) => Some(text.clone()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        })
}

fn parse_position(command: &Value) -> (Option<f32>, Option<f32>) {
    if let Some(position) = command.get("pos") {
        if let Some(array) = position.as_array() {
            let x = array
                .first()
                .and_then(Value::as_f64)
                .map(|value| value as f32);
            let y = array
                .get(1)
                .and_then(Value::as_f64)
                .map(|value| value as f32);
            return (x, y);
        }
        let x = position
            .get("x")
            .and_then(Value::as_f64)
            .map(|value| value as f32);
        let y = position
            .get("y")
            .and_then(Value::as_f64)
            .map(|value| value as f32);
        return (x, y);
    }
    let x = command
        .get("x")
        .and_then(Value::as_f64)
        .map(|value| value as f32);
    let y = command
        .get("y")
        .and_then(Value::as_f64)
        .map(|value| value as f32);
    (x, y)
}

fn prop_f32(props: &Value, key: &str, fallback: f32) -> f32 {
    props
        .get(key)
        .and_then(Value::as_f64)
        .map(|value| value as f32)
        .or_else(|| {
            props
                .get(key)
                .and_then(Value::as_str)
                .and_then(|text| text.parse::<f32>().ok())
        })
        .unwrap_or(fallback)
}

fn prop_u32(props: &Value, key: &str, fallback: u32) -> u32 {
    props
        .get(key)
        .and_then(Value::as_u64)
        .map(|value| value as u32)
        .or_else(|| {
            props
                .get(key)
                .and_then(Value::as_str)
                .and_then(|text| text.trim().parse::<u32>().ok())
        })
        .unwrap_or(fallback)
}

fn prop_bool(props: &Value, key: &str, fallback: bool) -> bool {
    props.get(key).and_then(Value::as_bool).unwrap_or(fallback)
}

fn prop_string(props: &Value, key: &str, fallback: &str) -> String {
    props
        .get(key)
        .and_then(Value::as_str)
        .map(|text| text.to_owned())
        .unwrap_or_else(|| fallback.to_owned())
}

fn prop_u64(props: &Value, key: &str, fallback: u64) -> u64 {
    let Some(value) = props.get(key) else {
        return fallback;
    };
    if let Some(number) = value.as_u64() {
        return number;
    }
    if let Some(text) = value.as_str() {
        let text = text.trim();
        if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
            return u64::from_str_radix(hex, 16).unwrap_or(fallback);
        }
        return text.parse::<u64>().unwrap_or(fallback);
    }
    fallback
}

pub fn parse_color_value(value: &Value) -> Option<u32> {
    match value {
        Value::String(text) => parse_hex_color(text),
        Value::Number(number) => number.as_u64().map(|value| value as u32),
        _ => None,
    }
}

pub fn parse_hex_color(text: &str) -> Option<u32> {
    let text = text.trim().trim_start_matches('#');
    match text.len() {
        6 => u32::from_str_radix(text, 16)
            .ok()
            .map(|value| 0xFF00_0000 | value),
        8 => u32::from_str_radix(text, 16).ok(),
        _ => None,
    }
}

fn node_color(props: &Value, fallback: u32) -> u32 {
    props
        .get("color")
        .and_then(parse_color_value)
        .unwrap_or(fallback)
}

/// 把 AI 返回的 kind 字符串 + props 转成真正的节点。
pub fn node_kind_from_ai(kind: &str, props: &Value) -> Result<NodeKind, String> {
    let normalized = kind.trim().to_ascii_lowercase();
    let normalized = normalized.as_str();
    Ok(match normalized {
        "start" | "开始" => NodeKind::Start,
        "loop" | "循环" => NodeKind::Loop {
            outputs: prop_u32(props, "outputs", 4).clamp(1, 8),
        },
        "flow_dispatch" | "流程分发" | "loop_dispatch" | "循环分发" => {
            NodeKind::FlowDispatch {
                outputs: prop_u32(props, "outputs", 2).max(1),
            }
        }
        "result_dispatch" | "结果分发" => NodeKind::ResultDispatch {
            outputs: prop_u32(props, "outputs", 2).max(1),
        },
        "constant" | "常量输出" => NodeKind::Constant {
            value_type: ValueType::parse(&prop_string(props, "value_type", "f32"))
                .unwrap_or(ValueType::F32),
            count: prop_u32(props, "count", 1).clamp(1, 16),
            value: prop_string(props, "value", "0"),
        },
        "process" | "查找进程" | "进程" => NodeKind::Process {
            name: prop_string(props, "name", "game.exe"),
            handle_outputs: prop_u32(props, "handle_outputs", 1).clamp(1, 8),
        },
        "handle_dispatch" | "句柄分发" => NodeKind::HandleDispatch {
            outputs: prop_u32(props, "outputs", 2).max(1),
        },
        "base_finder" | "找基址" | "找基本地址" => NodeKind::BaseFinder {
            settings: crate::model::BaseFinderSettings {
                address: prop_u64(props, "address", 0),
                max_depth: prop_u32(props, "max_depth", 3).clamp(1, 6) as u8,
                max_offset: prop_u64(props, "max_offset", 0x400).min(0x10000) as u32,
                ..Default::default()
            },
        },
        "module" | "模块" | "获取模块" => NodeKind::Module {
            module: prop_string(props, "module", "server.dll"),
        },
        "game_window" | "游戏窗口" | "获取游戏窗口" => NodeKind::GameWindow,
        "read_memory" | "read" | "读取内存链" => NodeKind::ReadMemory {
            address: prop_u64(props, "address", 0),
            offsets: prop_string(props, "offsets", "0x0"),
            size: prop_u32(props, "size", 4).clamp(1, 4096),
            value_type: props
                .get("value_type")
                .and_then(Value::as_str)
                .and_then(ValueType::parse)
                .unwrap_or(ValueType::U32),
            count: prop_u32(props, "count", 1).clamp(1, 16),
        },
        "world_to_screen" | "世界坐标转屏幕" => NodeKind::WorldToScreen {
            width: prop_f32(props, "width", 50.0).clamp(1.0, 500.0),
            height: prop_f32(props, "height", 100.0).clamp(1.0, 500.0),
        },
        "matrix_finder" | "相机矩阵查找" => NodeKind::MatrixFinder {
            address: prop_u64(props, "address", 0),
            offsets: prop_string(props, "offsets", ""),
        },
        "self_finder" | "找自身坐标" => NodeKind::SelfFinder {
            address: prop_u64(props, "address", 0),
            offsets: prop_string(props, "offsets", ""),
        },
        "target_finder" | "找目标坐标" => NodeKind::TargetFinder {
            address: prop_u64(props, "address", 0),
            offsets: prop_string(props, "offsets", ""),
            mode: TargetFinderMode::Trail,
            radius: prop_f32(props, "radius", 500.0).clamp(0.5, 10_000.0),
            center_range: prop_f32(props, "center_range", 50.0).clamp(0.5, 10_000.0),
        },
        "write_memory" | "write" | "写入内存链" => NodeKind::WriteMemory {
            address: prop_u64(props, "address", 0),
            offsets: prop_string(props, "offsets", "0x0"),
            value_type: props
                .get("value_type")
                .and_then(Value::as_str)
                .and_then(ValueType::parse)
                .unwrap_or(ValueType::U32),
            value: prop_string(props, "value", "0"),
        },
        "box_overlay" | "box" | "方框" | "绘制方框" => NodeKind::BoxOverlay {
            x: prop_f32(props, "x", 40.0),
            y: prop_f32(props, "y", 20.0),
            width: prop_f32(props, "width", 20.0),
            height: prop_f32(props, "height", 40.0),
            color: node_color(props, 0xFF78B5FF),
        },
        "crosshair" | "准星" | "绘制准星" => NodeKind::Crosshair {
            size: prop_f32(props, "size", 18.0),
            color: node_color(props, 0xFF59C98E),
        },
        "comment" | "注释" => NodeKind::Comment {
            text: prop_string(props, "text", ""),
        },
        "fill_rect" | "rect" | "矩形" | "绘制矩形" => NodeKind::FillRect {
            x: prop_f32(props, "x", 40.0),
            y: prop_f32(props, "y", 20.0),
            width: prop_f32(props, "width", 20.0),
            height: prop_f32(props, "height", 40.0),
            color: node_color(props, 0xFF78B5FF),
        },
        "line" | "线条" | "绘制线条" => NodeKind::LineOverlay {
            x1: prop_f32(props, "x1", 25.0),
            y1: prop_f32(props, "y1", 25.0),
            x2: prop_f32(props, "x2", 75.0),
            y2: prop_f32(props, "y2", 75.0),
            thickness: prop_f32(props, "thickness", 2.0),
            color: node_color(props, 0xFFFF5A5A),
        },
        "curve" | "曲线" | "绘制曲线" => NodeKind::CurveOverlay {
            points: prop_string(props, "points", "10,80;30,20;70,20;90,80"),
            thickness: prop_f32(props, "thickness", 2.0),
            color: node_color(props, 0xFF59C98E),
        },
        "circle" | "圆" | "绘制圆形" => NodeKind::CircleOverlay {
            x: prop_f32(props, "x", 50.0),
            y: prop_f32(props, "y", 50.0),
            radius: prop_f32(props, "radius", 10.0),
            filled: prop_bool(props, "filled", false),
            color: node_color(props, 0xFFFFD34D),
        },
        "text" | "文字" | "绘制文字" => NodeKind::TextOverlay {
            x: prop_f32(props, "x", 40.0),
            y: prop_f32(props, "y", 20.0),
            size: prop_f32(props, "size", 18.0),
            text: prop_string(props, "text", "文本"),
            color: node_color(props, 0xFFFFFFFF),
        },
        "image" | "图片" | "绘制图片" => NodeKind::ImageOverlay {
            x: prop_f32(props, "x", 40.0),
            y: prop_f32(props, "y", 20.0),
            width: prop_f32(props, "width", 20.0),
            height: prop_f32(props, "height", 20.0),
            path: prop_string(props, "path", ""),
            alpha: prop_f32(props, "alpha", 100.0),
        },
        "group" | "分组" | "分组备注" => NodeKind::Group {
            title: prop_string(props, "title", "分组备注"),
            width: prop_f32(props, "width", 760.0).clamp(280.0, 3000.0),
            height: prop_f32(props, "height", 520.0).clamp(180.0, 3000.0),
            color: node_color(props, 0xFF7E8CE0),
        },
        other => return Err(format!("未知节点类型：{other}")),
    })
}

/// 修改已有节点参数（AI update_node 用）。
pub fn apply_node_props(kind: &mut NodeKind, props: &Value) -> Result<(), String> {
    if !props.is_object() {
        return Err("props 必须是对象".to_owned());
    }
    match kind {
        NodeKind::KMAuto(_) => Err("请在画布中编辑自动化节点参数".to_owned()),
        NodeKind::Start | NodeKind::GameWindow => Ok(()),
        NodeKind::Loop { outputs } => {
            if props.get("outputs").is_some() {
                *outputs = prop_u32(props, "outputs", *outputs).clamp(1, 8);
            }
            Ok(())
        }
        NodeKind::FlowDispatch { outputs }
        | NodeKind::ResultDispatch { outputs }
        | NodeKind::HandleDispatch { outputs } => {
            if props.get("outputs").is_some() {
                *outputs = prop_u32(props, "outputs", *outputs).max(1);
            }
            Ok(())
        }
        NodeKind::Constant {
            value_type,
            value,
            count,
        } => {
            if props.get("value_type").is_some() {
                *value_type =
                    ValueType::parse(&prop_string(props, "value_type", value_type.label()))
                        .unwrap_or(*value_type);
            }
            if props.get("count").is_some() {
                *count = prop_u32(props, "count", *count).clamp(1, 16);
            }
            if props.get("value").is_some() {
                *value = prop_string(props, "value", value);
            }
            Ok(())
        }
        NodeKind::Process {
            name,
            handle_outputs,
        } => {
            if props.get("name").is_some() {
                *name = prop_string(props, "name", name);
            }
            if props.get("handle_outputs").is_some() {
                *handle_outputs = prop_u32(props, "handle_outputs", *handle_outputs).clamp(1, 8);
            }
            Ok(())
        }
        NodeKind::BaseFinder { settings } => {
            settings.address = prop_u64(props, "address", settings.address);
            settings.max_depth =
                prop_u32(props, "max_depth", settings.max_depth as u32).clamp(1, 6) as u8;
            settings.max_offset =
                prop_u64(props, "max_offset", settings.max_offset as u64).min(0x10000) as u32;
            Ok(())
        }
        NodeKind::Module { module } => {
            if props.get("module").is_some() {
                *module = prop_string(props, "module", module);
            }
            Ok(())
        }
        NodeKind::ReadMemory {
            address,
            offsets,
            size,
            value_type,
            count,
        } => {
            if props.get("address").is_some() {
                *address = prop_u64(props, "address", *address);
            }
            if props.get("offsets").is_some() {
                *offsets = prop_string(props, "offsets", offsets);
            }
            if props.get("size").is_some() {
                *size = prop_u32(props, "size", *size).clamp(1, 4096);
            }
            if let Some(next) = props
                .get("value_type")
                .and_then(Value::as_str)
                .and_then(ValueType::parse)
            {
                *value_type = next;
            }
            if props.get("count").is_some() {
                *count = prop_u32(props, "count", *count).clamp(1, 16);
            }
            Ok(())
        }
        NodeKind::WorldToScreen { width, height } => {
            if props.get("width").is_some() {
                *width = prop_f32(props, "width", *width).clamp(1.0, 500.0);
            }
            if props.get("height").is_some() {
                *height = prop_f32(props, "height", *height).clamp(1.0, 500.0);
            }
            Ok(())
        }
        NodeKind::MatrixFinder { address, offsets } | NodeKind::SelfFinder { address, offsets } => {
            if props.get("address").is_some() {
                *address = prop_u64(props, "address", *address);
            }
            if props.get("offsets").is_some() {
                *offsets = prop_string(props, "offsets", offsets);
            }
            Ok(())
        }
        NodeKind::TargetFinder {
            address,
            offsets,
            mode,
            radius,
            center_range,
        } => {
            if props.get("address").is_some() {
                *address = prop_u64(props, "address", *address);
            }
            if props.get("offsets").is_some() {
                *offsets = prop_string(props, "offsets", offsets);
            }
            *mode = TargetFinderMode::Trail;
            if props.get("radius").is_some() {
                *radius = prop_f32(props, "radius", *radius).clamp(0.5, 10_000.0);
            }
            if props.get("center_range").is_some() {
                *center_range = prop_f32(props, "center_range", *center_range).clamp(0.5, 10_000.0);
            }
            Ok(())
        }
        NodeKind::WriteMemory {
            address,
            offsets,
            value_type,
            value,
        } => {
            if props.get("address").is_some() {
                *address = prop_u64(props, "address", *address);
            }
            if props.get("offsets").is_some() {
                *offsets = prop_string(props, "offsets", offsets);
            }
            if let Some(next) = props
                .get("value_type")
                .and_then(Value::as_str)
                .and_then(ValueType::parse)
            {
                *value_type = next;
            }
            if props.get("value").is_some() {
                *value = prop_string(props, "value", value);
            }
            Ok(())
        }
        NodeKind::BoxOverlay {
            x,
            y,
            width,
            height,
            color,
        } => {
            *x = prop_f32(props, "x", *x);
            *y = prop_f32(props, "y", *y);
            *width = prop_f32(props, "width", *width);
            *height = prop_f32(props, "height", *height);
            if props.get("color").is_some() {
                *color = node_color(props, *color);
            }
            Ok(())
        }
        NodeKind::Crosshair { size, color } => {
            *size = prop_f32(props, "size", *size);
            if props.get("color").is_some() {
                *color = node_color(props, *color);
            }
            Ok(())
        }
        NodeKind::Group {
            title,
            width,
            height,
            color,
        } => {
            if props.get("title").is_some() {
                *title = prop_string(props, "title", title);
            }
            if props.get("width").is_some() {
                *width = prop_f32(props, "width", *width).clamp(280.0, 3000.0);
            }
            if props.get("height").is_some() {
                *height = prop_f32(props, "height", *height).clamp(180.0, 3000.0);
            }
            if props.get("color").is_some() {
                *color = node_color(props, *color);
            }
            Ok(())
        }
        NodeKind::Comment { text } => {
            if props.get("text").is_some() {
                *text = prop_string(props, "text", text);
            }
            Ok(())
        }
        NodeKind::FillRect {
            x,
            y,
            width,
            height,
            color,
        } => {
            *x = prop_f32(props, "x", *x);
            *y = prop_f32(props, "y", *y);
            *width = prop_f32(props, "width", *width);
            *height = prop_f32(props, "height", *height);
            if props.get("color").is_some() {
                *color = node_color(props, *color);
            }
            Ok(())
        }
        NodeKind::LineOverlay {
            x1,
            y1,
            x2,
            y2,
            thickness,
            color,
        } => {
            *x1 = prop_f32(props, "x1", *x1);
            *y1 = prop_f32(props, "y1", *y1);
            *x2 = prop_f32(props, "x2", *x2);
            *y2 = prop_f32(props, "y2", *y2);
            *thickness = prop_f32(props, "thickness", *thickness);
            if props.get("color").is_some() {
                *color = node_color(props, *color);
            }
            Ok(())
        }
        NodeKind::CurveOverlay {
            points,
            thickness,
            color,
        } => {
            if props.get("points").is_some() {
                *points = prop_string(props, "points", points);
            }
            *thickness = prop_f32(props, "thickness", *thickness);
            if props.get("color").is_some() {
                *color = node_color(props, *color);
            }
            Ok(())
        }
        NodeKind::CircleOverlay {
            x,
            y,
            radius,
            filled,
            color,
        } => {
            *x = prop_f32(props, "x", *x);
            *y = prop_f32(props, "y", *y);
            *radius = prop_f32(props, "radius", *radius);
            if props.get("filled").is_some() {
                *filled = prop_bool(props, "filled", *filled);
            }
            if props.get("color").is_some() {
                *color = node_color(props, *color);
            }
            Ok(())
        }
        NodeKind::TextOverlay {
            x,
            y,
            size,
            text,
            color,
        } => {
            *x = prop_f32(props, "x", *x);
            *y = prop_f32(props, "y", *y);
            *size = prop_f32(props, "size", *size);
            if props.get("text").is_some() {
                *text = prop_string(props, "text", text);
            }
            if props.get("color").is_some() {
                *color = node_color(props, *color);
            }
            Ok(())
        }
        NodeKind::ImageOverlay {
            x,
            y,
            width,
            height,
            path,
            alpha,
        } => {
            *x = prop_f32(props, "x", *x);
            *y = prop_f32(props, "y", *y);
            *width = prop_f32(props, "width", *width);
            *height = prop_f32(props, "height", *height);
            if props.get("path").is_some() {
                *path = prop_string(props, "path", path);
            }
            *alpha = prop_f32(props, "alpha", *alpha).clamp(0.0, 100.0);
            Ok(())
        }
    }
}

/// 自动排版：按流程执行深度分列，同列纵向排列。AI 新增节点后调用。
pub fn auto_layout(graph: &mut Graph) {
    use std::collections::{HashMap, VecDeque};
    if graph.nodes.is_empty() {
        return;
    }
    let ids = graph.nodes.iter().map(|node| node.id).collect::<Vec<_>>();
    let mut depth = HashMap::<u64, usize>::new();
    let mut flow_children = HashMap::<u64, Vec<u64>>::new();
    let mut has_flow_input = std::collections::HashSet::new();
    for edge in &graph.edges {
        if edge.output == "next" || edge.input == "flow" {
            flow_children.entry(edge.from).or_default().push(edge.to);
            has_flow_input.insert(edge.to);
        }
    }
    let mut queue = VecDeque::new();
    for id in &ids {
        if !has_flow_input.contains(id) {
            depth.insert(*id, 0);
            queue.push_back(*id);
        }
    }
    if queue.is_empty() {
        if let Some(first) = ids.first() {
            depth.insert(*first, 0);
            queue.push_back(*first);
        }
    }
    while let Some(id) = queue.pop_front() {
        let current = *depth.get(&id).unwrap_or(&0);
        if let Some(children) = flow_children.get(&id) {
            for child in children {
                let next = current + 1;
                let entry = depth.entry(*child).or_insert(next);
                if *entry < next {
                    *entry = next;
                }
                queue.push_back(*child);
            }
        }
    }
    let mut columns = HashMap::<usize, Vec<u64>>::new();
    for id in &ids {
        let depth = depth.get(id).copied().unwrap_or(0);
        columns.entry(depth).or_default().push(*id);
    }
    let mut sorted_depths = columns.keys().copied().collect::<Vec<_>>();
    sorted_depths.sort_unstable();
    let mut x = 80.0;
    for column in sorted_depths {
        let members = columns.get_mut(&column).expect("列必须存在");
        members.sort_unstable();
        let mut y = 80.0;
        let mut column_width = NODE_WIDTH;
        for id in members.iter() {
            if let Some(node) = graph.nodes.iter_mut().find(|node| node.id == *id) {
                node.x = x;
                node.y = y;
                column_width = column_width.max(node.width());
                y += node.height() + 40.0;
            }
        }
        x += column_width + 90.0;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "使用本机已保存的 AI 配置，可能产生 API 费用"]
    fn live_saved_connection() {
        let result = super::test_connection(&super::AiSettings::load());
        assert!(result.is_ok(), "AI 请求失败");
        assert!(
            result.unwrap().trim().eq_ignore_ascii_case("OK"),
            "未收到 OK"
        );
    }

    use super::*;

    #[test]
    fn parses_fenced_command_reply() {
        let raw = "我来帮你搭建这个流程。\n```json\n{\"commands\":[{\"op\":\"clear\"},{\"op\":\"add_node\",\"key\":\"p\",\"kind\":\"process\",\"props\":{\"name\":\"game.exe\"}},{\"op\":\"layout\"}]}\n```\n";
        let reply = parse_reply(raw);
        assert!(reply.text.contains("帮你搭建"));
        assert_eq!(reply.actions.len(), 3);
        assert!(matches!(reply.actions[0], AiAction::Clear));
        match &reply.actions[1] {
            AiAction::AddNode { key, kind, .. } => {
                assert_eq!(key, "p");
                assert!(matches!(kind, NodeKind::Process { name, .. } if name == "game.exe"));
            }
            other => panic!("意外指令：{other:?}"),
        }
    }

    #[test]
    fn reply_without_json_is_plain_text() {
        let reply = parse_reply("读取 f32 时请把长度设置成 4 字节。");
        assert_eq!(reply.actions.len(), 0);
        assert!(reply.text.contains("f32"));
    }

    #[test]
    fn maps_hex_colors_with_alpha() {
        assert_eq!(parse_hex_color("#78B5FF"), Some(0xFF78B5FF));
        assert_eq!(parse_hex_color("FF78B5FF"), Some(0xFF78B5FF));
        assert_eq!(parse_hex_color("#78B5F"), None);
    }

    #[test]
    fn parses_new_drawing_kinds() {
        let props = json!({"x":10,"y":20,"width":30,"height":40,"color":"#FF0000"});
        let kind = node_kind_from_ai("fill_rect", &props).unwrap();
        assert!(
            matches!(kind, NodeKind::FillRect { width, .. } if (width - 30.0).abs() < f32::EPSILON)
        );
        assert!(node_kind_from_ai("line", &json!({})).is_ok());
        assert!(node_kind_from_ai("curve", &json!({})).is_ok());
        assert!(node_kind_from_ai("circle", &json!({})).is_ok());
        assert!(node_kind_from_ai("text", &json!({})).is_ok());
        assert!(node_kind_from_ai("image", &json!({})).is_ok());
        assert!(matches!(
            node_kind_from_ai("loop", &json!({})).unwrap(),
            NodeKind::Loop { .. }
        ));
        assert!(matches!(
            node_kind_from_ai("game_window", &json!({})).unwrap(),
            NodeKind::GameWindow
        ));
        assert!(matches!(
            node_kind_from_ai("world_to_screen", &json!({"width":60,"height":120})).unwrap(),
            NodeKind::WorldToScreen { width, height }
                if (width - 60.0).abs() < f32::EPSILON && (height - 120.0).abs() < f32::EPSILON
        ));
        assert!(matches!(
            node_kind_from_ai("matrix_finder", &json!({"address":"0x1234","offsets":"0x2D4"}))
                .unwrap(),
            NodeKind::MatrixFinder { address, offsets }
                if address == 0x1234 && offsets == "0x2D4"
        ));
        assert!(matches!(
            node_kind_from_ai("self_finder",&json!({"address":"0x2340","offsets":"0x8"})).unwrap(),
            NodeKind::SelfFinder {address:0x2340,offsets} if offsets=="0x8"
        ));
        assert!(matches!(
            node_kind_from_ai("flow_dispatch", &json!({"outputs":4})).unwrap(),
            NodeKind::FlowDispatch { outputs: 4 }
        ));
        assert!(matches!(
            node_kind_from_ai("result_dispatch", &json!({"outputs":3})).unwrap(),
            NodeKind::ResultDispatch { outputs: 3 }
        ));
        assert!(matches!(
            node_kind_from_ai(
                "constant",
                &json!({"value_type":"f32","count":2,"value":"12.5,13.5"})
            )
            .unwrap(),
            NodeKind::Constant { value_type, value, count }
                if value_type == ValueType::F32 && value == "12.5,13.5" && count == 2
        ));
        assert!(matches!(
            node_kind_from_ai(
                "group",
                &json!({"title":"绘制节点","width":800,"height":500})
            )
            .unwrap(),
            NodeKind::Group { title, width, height, .. }
                if title == "绘制节点" && width == 800.0 && height == 500.0
        ));
        assert!(node_kind_from_ai("not_a_node", &json!({})).is_err());
    }

    #[test]
    fn plan_builds_and_validates_graph() {
        let raw = "说明\n```json\n{\"commands\":[\
{\"op\":\"clear\"},\
{\"op\":\"add_node\",\"key\":\"p\",\"kind\":\"process\",\"props\":{\"name\":\"game.exe\"}},\
{\"op\":\"add_node\",\"key\":\"m\",\"kind\":\"module\",\"props\":{\"module\":\"server.dll\"}},\
{\"op\":\"add_node\",\"key\":\"r\",\"kind\":\"read_memory\",\"props\":{\"address\":\"0x70A478\",\"offsets\":\"0x164\",\"size\":4,\"value_type\":\"f32\"}},\
{\"op\":\"add_node\",\"key\":\"t\",\"kind\":\"text\",\"props\":{\"x\":42,\"y\":20,\"size\":18,\"text\":\"目标\",\"color\":\"#FFFFFF\"}},\
{\"op\":\"connect\",\"from\":\"p\",\"output\":\"next\",\"to\":\"m\",\"input\":\"flow\"},\
{\"op\":\"connect\",\"from\":\"p\",\"output\":\"process\",\"to\":\"m\",\"input\":\"process\"},\
{\"op\":\"connect\",\"from\":\"m\",\"output\":\"next\",\"to\":\"r\",\"input\":\"flow\"},\
{\"op\":\"connect\",\"from\":\"m\",\"output\":\"base\",\"to\":\"r\",\"input\":\"base\"},\
{\"op\":\"layout\"}\
]}\n```";
        let reply = parse_reply(raw);
        let mut graph = Graph::new();
        let result = apply_actions_to_graph(&mut graph, &reply.actions);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(result.added.len(), 4);
        assert_eq!(graph.nodes.len(), 5);
        assert!(graph.validate().is_ok());
        let text = graph
            .nodes
            .iter()
            .find(|node| matches!(node.kind, NodeKind::TextOverlay { .. }))
            .expect("文字节点应存在");
        assert!(text.x >= 80.0);
    }

    #[test]
    fn auto_layout_orders_flow_left_to_right() {
        let mut graph = Graph::new();
        let process = graph.add_node(
            NodeKind::Process {
                name: "game.exe".to_owned(),
                handle_outputs: 1,
            },
            900.0,
            900.0,
        );
        let comment = graph.add_node(
            NodeKind::Comment {
                text: "注释".to_owned(),
            },
            500.0,
            500.0,
        );
        graph.edges.push(crate::model::Edge {
            from: graph.nodes[0].id,
            output: "next".to_owned(),
            to: process,
            input: "flow".to_owned(),
        });
        auto_layout(&mut graph);
        let start_id = graph.nodes[0].id;
        let start = graph.node(start_id).unwrap();
        let process_node = graph.node(process).unwrap();
        assert!(process_node.x > start.x);
        assert_eq!(graph.node(comment).unwrap().x, 80.0);
    }
}
