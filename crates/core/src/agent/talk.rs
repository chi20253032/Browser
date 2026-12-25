//! The built-in AI: hands the user's wish to a model and carries out what it asks for.
use super::{Driver, Link, Need, Output, RULES, Way, tools};
use anthropic::ClientBuilder;
use anthropic::transport::{AttemptOptions, Body, HttpClient, TransportError, http};
use anthropic::types::beta::messages::{
    BetaBase64ImageSourceMediaType, BetaCacheControl, BetaContentBlock, BetaContentBlockParam, BetaEffortLevel, BetaFallbacksParam,
    BetaImageBlockParamSource, BetaMessage, BetaMessageParam, BetaOutputConfig, BetaStopReason, BetaThinkingConfigAdaptive,
    BetaThinkingDisplayMode, BetaTool, BetaToolInputSchema, BetaToolResultBlockParam, BetaToolResultBlockParamContentItem, MessageCreateParams,
};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

/// Lets the phone's system make the requests, with its own certificates and proxies.
struct Through(Link);

impl HttpClient for Through {
    async fn send(&self, request: http::Request<Body>, _: AttemptOptions) -> Result<http::Response<Body>, TransportError> {
        let (head, body) = request.into_parts();
        let body = body.as_bytes().map(|b| String::from_utf8_lossy(b).into_owned()).ok_or_else(|| TransportError::other("not text"))?;
        let headers = head.headers.iter().filter_map(|(k, v)| Some((k.to_string(), v.to_str().ok()?.to_owned()))).collect();
        let (reply, answer) = std::sync::mpsc::channel();
        let need = Need::Fetch { url: head.uri.to_string(), method: head.method.to_string(), headers, body };
        self.0.to.send(super::Request { need, reply }).map_err(TransportError::other)?;
        let got = loop {
            match answer.try_recv() {
                Ok(a) => break a.map_err(TransportError::other)?,
                Err(std::sync::mpsc::TryRecvError::Empty) => tokio::time::sleep(Duration::from_millis(15)).await,
                Err(e) => return Err(TransportError::other(e)),
            }
        };
        let mut response = http::Response::builder().status(got["status"].as_u64().unwrap_or(502) as u16);
        for h in got["headers"].as_array().into_iter().flatten() {
            let (Some(k), Some(v)) = (h[0].as_str(), h[1].as_str()) else { continue };
            // The system has already unpacked the body.
            if !["content-encoding", "content-length", "transfer-encoding"].contains(&k.to_ascii_lowercase().as_str()) { response = response.header(k, v) }
        }
        response.body(Body::from(got["body"].as_str().unwrap_or_default().to_owned())).map_err(TransportError::other)
    }
}

/// Against a model that goes round in circles at the user's expense.
const TURNS: usize = 80;

/// The models on offer, and what they are called.
pub const MODELS: [(&str, &str); 3] =
    [("claude-opus-5-6", "Claude Opus 5.6"), ("claude-sonnet-5-6", "Claude Sonnet 5.6"), ("claude-haiku-5-5", "Claude Haiku 5.5")];

#[derive(Clone, PartialEq)]
pub enum Brain {
    /// Anthropic's service, with the user's own key.
    Claude { model: String, key: String },
    /// A program on this computer that speaks the same protocol.
    Local { url: String, model: String },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Say {
    /// What it is doing.
    Doing(String),
    Answer(String),
    Problem(String),
    /// Finished; these steps can be saved.
    Done(Vec<serde_json::Value>),
}

pub fn run(brain: Brain, mut driver: Driver, wishes: Receiver<String>, say: Sender<Say>) {
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(r) => r,
        Err(e) => { let _ = say.send(Say::Problem(e.to_string())); return }
    };
    let mut talk = match Talk::new(brain, &driver.link) {
        Ok(t) => t,
        Err(e) => { let _ = say.send(Say::Problem(e)); return }
    };
    while let Ok(wish) = wishes.recv() {
        driver.take_steps();
        let out = runtime.block_on(talk.answer(&wish, &mut driver, &say));
        let _ = say.send(match out { Ok(text) => Say::Answer(text), Err(e) => Say::Problem(e) });
        if say.send(Say::Done(driver.take_steps())).is_err() { return }
    }
}

struct Talk {
    client: anthropic::Client,
    /// The whole conversation. It only ever grows: models check that their past is unchanged.
    params: MessageCreateParams,
}

impl Talk {
    fn new(brain: Brain, link: &Link) -> Result<Self, String> {
        let bad = |e: &dyn std::fmt::Display| format!("AIに接続できません: {e}");
        let (client, model, claude) = match brain {
            Brain::Claude { model, key } if link.way == Way::Phone =>
                (ClientBuilder::new().api_key(key).http_client(Through(link.clone())).build().map_err(|e| bad(&e))?, model, true),
            Brain::Claude { model, key } => (ClientBuilder::new().api_key(key).build().map_err(|e| bad(&e))?, model, true),
            // The user's key never leaves for another program.
            Brain::Local { url, model } => {
                let builder = ClientBuilder::new().api_key("local").base_url(url);
                #[cfg(feature = "net")]
                let builder = builder.no_proxy();
                (builder.build().map_err(|e| bad(&e))?, model, false)
            }
        };
        let mut params = MessageCreateParams::new(model.as_str(), Vec::<BetaMessageParam>::new(), 16000).system(RULES);
        for (name, description, schema) in tools() {
            let schema = BetaToolInputSchema::try_from(schema).map_err(|e| bad(&e))?;
            params = params.add_tool(BetaTool::new(name, schema).description(description));
        }
        if claude {
            params = params.cache_control(BetaCacheControl::ephemeral())
                .add_beta("thinking-display-updates-2026-08-18")
                .output_config(BetaOutputConfig::new().effort(BetaEffortLevel::Low));
            // The smallest model has neither progress notes nor a stand-in.
            if !model.contains("haiku") {
                params = params.thinking(BetaThinkingConfigAdaptive::new().display(BetaThinkingDisplayMode::Updates))
                    .add_beta("server-side-fallback-2026-07-01").fallbacks(BetaFallbacksParam::Default);
            }
        }
        Ok(Self { client, params })
    }

    async fn send(&self, driver: &Driver) -> Result<BetaMessage, String> {
        let messages = self.client.beta().messages();
        let stopped = async {
            while !driver.link.stop.load(Ordering::Relaxed) { tokio::time::sleep(Duration::from_millis(50)).await }
        };
        tokio::select! {
            m = messages.create(&self.params) => m.map_err(|e| format!("AIの応答を受け取れませんでした: {e}")),
            () = stopped => Err(super::STOPPED.into()),
        }
    }

    async fn answer(&mut self, wish: &str, driver: &mut Driver, say: &Sender<Say>) -> Result<String, String> {
        let before = self.params.clone();
        self.params = self.params.clone().add_message(BetaMessageParam::user(wish));
        let done = self.work(driver, say).await;
        // A conversation that breaks off in the middle cannot be continued.
        if done.is_err() { self.params = before }
        done
    }

    async fn work(&mut self, driver: &mut Driver, say: &Sender<Say>) -> Result<String, String> {
        for _ in 0..TURNS {
            let mut reply = self.send(driver).await?;
            tidy(&mut reply.content);
            for b in &reply.content {
                let text = match b { BetaContentBlock::Thinking(t) => &t.thinking, BetaContentBlock::Text(t) => &t.text, _ => continue };
                if reply.stop_reason == Some(BetaStopReason::ToolUse) && !text.trim().is_empty() { let _ = say.send(Say::Doing(text.trim().to_owned())); }
            }
            match reply.stop_reason {
                Some(BetaStopReason::ToolUse) => {
                    let mut results: Vec<BetaContentBlockParam> = Vec::new();
                    for b in &reply.content {
                        let BetaContentBlock::ToolUse(call) = b else { continue };
                        let _ = say.send(Say::Doing(doing(&call.name, &call.input)));
                        let result = BetaToolResultBlockParam::new(&call.id);
                        let result = match driver.call(&call.name, &call.input) {
                            Ok(Output::Text(t)) => result.add_block(BetaToolResultBlockParamContentItem::text(t)),
                            Ok(Output::Picture(p)) => result.add_block(BetaToolResultBlockParamContentItem::image(
                                BetaImageBlockParamSource::base64(p, BetaBase64ImageSourceMediaType::Png))),
                            Err(e) if e == super::STOPPED => return Err(e),
                            Err(e) => result.add_block(BetaToolResultBlockParamContentItem::text(e)).is_error(true),
                        };
                        results.push(result.into());
                    }
                    self.params = self.params.clone().add_message(reply).add_message(BetaMessageParam::user(results));
                }
                Some(BetaStopReason::PauseTurn) => self.params = self.params.clone().add_message(reply),
                Some(BetaStopReason::EndTurn) => {
                    let text: Vec<&str> = reply.content.iter().filter_map(|b| if let BetaContentBlock::Text(t) = b { Some(t.text.as_str()) } else { None }).collect();
                    let text = text.concat();
                    self.params = self.params.clone().add_message(reply);
                    return Ok(text);
                }
                Some(BetaStopReason::Refusal) => return Err("AIがこの依頼を断りました".into()),
                Some(BetaStopReason::MaxTokens) => return Err("AIの返答が長すぎて途中で切れました".into()),
                other => return Err(format!("AIが途中で止まりました（{other:?}）")),
            }
        }
        Err(format!("{TURNS}回やりとりしても終わらなかったので止めました"))
    }
}

/// What came before a change of model must not go back, except its text; nor may empty texts.
fn tidy(content: &mut Vec<BetaContentBlock>) {
    let change = content.iter().rposition(|b| b.kind() == "fallback").unwrap_or(0);
    let mut i = 0;
    content.retain(|b| {
        let old = i < change;
        i += 1;
        !(old && !matches!(b.kind(), "text" | "fallback") || matches!(b, BetaContentBlock::Text(t) if t.text.is_empty()))
    });
}

/// One line for the user about a call.
pub fn doing(name: &str, input: &serde_json::Value) -> String {
    let word = |k: &str| input[k].as_str().unwrap_or_default().to_owned();
    match name {
        "browser_open" => {
            let urls = super::list(&input["urls"]);
            format!("開く: {}", urls.iter().map(|u| crate::display_host(u)).collect::<Vec<_>>().join("、"))
        }
        "browser_do" => {
            let names = |s: &serde_json::Value| match s["do"].as_str() {
                Some("click") => "クリック", Some("type") => "入力", Some("select") => "選択", Some("press") => "キー",
                Some("scroll") => "スクロール", Some("back") => "戻る", Some("forward") => "進む", Some("reload") => "再読み込み", Some("login") => "ログイン情報を入力", Some("card") => "カードを入力", Some("file") => "ファイルを添付", Some("wait") => "待つ", _ => "操作",
            };
            input["steps"].as_array().into_iter().flatten().map(names).collect::<Vec<_>>().join(" → ")
        }
        "browser_look" => "画面を見る".into(),
        "browser_close" => "タブを閉じる".into(),
        "browser_control" => format!("ブラウザを操作 {} {}", word("do"), word("name")),
        "browser_saved" => format!("保存した手順 {}{}", word("run"), word("save")),
        _ => format!("読む {}", word("find")),
    }
}
