use super::*;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{sleep, timeout};

#[test]
fn rejects_non_web_navigation_before_any_browser_access() {
    for url in [
        "about:blank",
        "file:///C:/data",
        "javascript:alert(1)",
        "data:text/html,X",
        "http://",
        "https://user:secret@host/",
    ] {
        assert!(page::http_url(url).is_err(), "{url}");
    }
}

struct Browser {
    child: Child,
    profile: PathBuf,
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.profile);
    }
}

impl Browser {
    async fn start() -> (Self, u16) {
        let bin = browser::installed_browser().expect("install Brave, Chrome or Edge");
        eprintln!("Testing {}", bin.display());
        let profile = std::env::temp_dir().join(format!("haste-cdp-{}", getrandom::u64().unwrap()));
        std::fs::create_dir(&profile).unwrap();
        let child = Command::new(bin)
            .arg(format!("--user-data-dir={}", profile.display()))
            .args([
                "--remote-debugging-port=0",
                "--headless=new",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-background-networking",
                "--disable-sync",
                "about:blank",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut browser = Self { child, profile };
        let port = timeout(Duration::from_secs(12), async {
            loop {
                assert!(
                    browser.child.try_wait().unwrap().is_none(),
                    "Browser exited during startup"
                );
                if let Ok(contents) =
                    std::fs::read_to_string(browser.profile.join("DevToolsActivePort"))
                {
                    if let Some(port) = contents.lines().next().and_then(|s| s.parse().ok()) {
                        break port;
                    }
                }
                sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("No DevToolsActivePort");
        (browser, port)
    }
}

async fn serve(stream: TcpStream) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream);
    let mut request = String::new();
    reader.read_line(&mut request).await?;
    let mut header = String::new();
    while reader.read_line(&mut header).await? > 0 && header != "\r\n" {
        header.clear();
    }
    let response = match request.split_whitespace().nth(1) {
        Some("/start") => "302 Found\r\nLocation: /page\r\n\r\n",
        Some("/page") => concat!(
            "200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\r\n",
            r#"
<title>Loading</title><input aria-label="Query" id="q"><input readonly id="locked"><button disabled id="off">Unavailable</button>
<button id="go" onclick="document.title = document.querySelector('#q').value + ':' + ++window.count"><span>Preview</span></button>
<form><button id="submit">Publish</button></form>
<img src="/missing"><script src="/slow.js"></script>"#
        ),
        Some("/slow.js") => {
            sleep(Duration::from_millis(750)).await;
            "200 OK\r\nContent-Type: application/javascript\r\n\r\nwindow.count=0; document.title='Ready';"
        }
        _ => "404 Not Found\r\nContent-Type: text/html\r\n\r\n<title>Missing</title>",
    };
    reader
        .get_mut()
        .write_all(format!("HTTP/1.1 {response}").as_bytes())
        .await
}

async fn run(handle: &Arc<CdpHandle>, tool: &str, args: Value) -> Result<Value> {
    let tools = handle.tools();
    let tool = tools.iter().find(|t| t.spec().name == tool).unwrap();
    let text = tool.call(args).await?;
    Ok(serde_json::from_str(&text).unwrap())
}

async fn direct_command(handle: &Arc<CdpHandle>, text: String) -> String {
    use crate::safety::DefaultGate;
    use crate::agent::{
        run::{AgentRun, RunChannels, RunConfig, RunEvent, RunOutcome},
        tools::ToolRegistry,
    };
    let mut registry = ToolRegistry::empty();
    for tool in handle.tools() {
        registry.add_local(tool);
    }
    let (_tx, steer) = mpsc::unbounded_channel();
    let (events, mut rx) = mpsc::unbounded_channel();
    let run = AgentRun::new(
        None,
        Arc::new(registry),
        Arc::new(DefaultGate::new()),
        Arc::new(crate::overlay::ConsoleOverlay::new(false)),
        RunConfig::default(),
        format!("isolated browser: {text}"),
        crate::context::WindowContext::unknown(),
        RunChannels {
            steer,
            events,
            cancel: Default::default(),
        },
    );
    let result = timeout(Duration::from_secs(8), run.run()).await.unwrap();
    let RunOutcome::Done { summary, .. } = result else {
        panic!("{result:?}")
    };
    assert!(matches!(
        rx.recv().await,
        Some(RunEvent::Finished {
            first_action: Some(_),
            ..
        })
    ));
    summary
}

#[tokio::test]
#[ignore = "starts a disposable headless Brave, Chrome or Edge"]
async fn isolated_browser_roundtrip() {
    let (mut browser, port) = Browser::start().await;
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", server.local_addr().unwrap());
    let listener = tokio::spawn(async move {
        while let Ok((stream, _)) = server.accept().await {
            tokio::spawn(serve(stream));
        }
    });
    let h = CdpHandle::new(port, Arc::default());
    let before = run(&h, "cdp_tabs", json!({})).await.unwrap();
    assert!(before
        .as_array()
        .unwrap()
        .iter()
        .any(|tab| tab["url"] == "about:blank"));
    assert!(run(&h, "cdp_snapshot", json!({})).await.is_err());
    let page = run(&h, "cdp_navigate", json!({"url":format!("{base}/start")}))
        .await
        .unwrap();
    assert_eq!(page, json!({"title":"Ready","url":format!("{base}/page")}));
    let tabs = run(&h, "cdp_tabs", json!({})).await.unwrap();
    let tabs = tabs.as_array().unwrap();
    assert!(tabs.iter().all(|tab| tab.as_object().unwrap().len() == 2
        && tab["title"].is_string()
        && tab["url"].is_string()));
    assert!(tabs.iter().any(|tab| tab["url"] == page["url"]));
    assert!(tabs.iter().any(|tab| tab["url"] == "about:blank"));

    let mut input = json!({"selector":"#q","text":"hello 'world'"});
    let inspected = run(&h, "cdp_inspect", input.clone()).await.unwrap();
    assert_eq!(inspected["type"], "text");
    input["expected_target"] = inspected["expected_target"].clone();
    assert_eq!(run(&h, "cdp_type", input).await.unwrap()["changed"], true);
    for invalid in [
        json!({"selector":"#missing","text":"wrong"}),
        json!({"selector":"#locked","text":"wrong"}),
        json!({"selector":"#off"}),
        json!({"x":-1,"y":0}),
        json!({"selector":"["}),
    ] {
        assert!(run(&h, "cdp_inspect", invalid).await.is_err());
    }
    let submit = run(&h, "cdp_inspect", json!({"selector":"#submit"}))
        .await
        .unwrap();
    assert_eq!(submit["type"], "submit");
    let mut click = json!({"selector":"#go span"});
    let inspected = run(&h, "cdp_inspect", click.clone()).await.unwrap();
    assert_eq!(inspected["type"], "button");
    assert_eq!(inspected["label"], "Preview");
    click["expected_target"] = inspected["expected_target"].clone();
    run(&h, "cdp_eval", json!({"expression":"const b=document.querySelector('#go'); b.replaceWith(b.cloneNode(true))"})).await.unwrap();
    assert!(run(&h, "cdp_click", click.clone()).await.is_err());
    click["expected_target"] =
        run(&h, "cdp_inspect", click.clone()).await.unwrap()["expected_target"].clone();
    run(&h, "cdp_click", click.clone()).await.unwrap();
    assert!(run(&h, "cdp_click", click).await.is_err());
    let snapshot = run(&h, "cdp_snapshot", json!({})).await.unwrap();
    assert_eq!(snapshot["title"], "hello 'world':1");
    assert!(direct_command(&h, "Find my localhost tab".into())
        .await
        .contains(&base));
    assert_eq!(
        direct_command(&h, format!("Open {base}/page")).await,
        "Opened 127.0.0.1."
    );
    // Closing the owned target must not redirect actions to the blank tab.
    {
        let session = h.session(false).await.unwrap();
        let _ = session.send("Page.close", json!({})).await;
        timeout(Duration::from_secs(4), session.tx.closed())
            .await
            .unwrap();
    }
    assert!(run(&h, "cdp_snapshot", json!({})).await.is_err());
    let error = run(&h, "cdp_navigate", json!({"url":format!("{base}/missing")}))
        .await
        .unwrap_err();
    assert!(error.message.contains("404"), "{error}");
    listener.abort();
    let _ = listener.await;
    assert!(run(&h, "cdp_navigate", json!({"url":base})).await.is_err());

    let _ = h
        .session
        .lock()
        .await
        .as_ref()
        .unwrap()
        .send("Browser.close", json!({}))
        .await;
    timeout(Duration::from_secs(4), async {
        while browser.child.try_wait().unwrap().is_none() {
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("Browser did not close");
    assert!(run(&h, "cdp_snapshot", json!({})).await.is_err());
}
