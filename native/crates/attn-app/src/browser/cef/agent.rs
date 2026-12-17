use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::os::raw::c_int;
use std::rc::Rc;

use cef::rc::Rc as _;
use cef::{
    Browser, CefString, DevToolsMessageObserver, ImplBrowser, ImplBrowserHost,
    ImplDevToolsMessageObserver, ImplFrame, Registration, WrapDevToolsMessageObserver,
    wrap_dev_tools_message_observer,
};
use serde_json::{Map, Value, json};

use super::super::Control;
use super::super::mac::{
    CONTROL_WORLD, OFF_SCREEN, action_script, domain_matches, envelope, reply, url_parts,
};

type Done = Box<dyn FnOnce(Result<Value, String>)>;

thread_local! {
    static PENDING: RefCell<HashMap<i64, Done>> = RefCell::new(HashMap::new());
    static NEXT: Cell<i64> = const { Cell::new(1) };
}

/// A page's line to Chrome's DevTools protocol, opened at its first agent verb.
#[derive(Clone, Default)]
pub(super) struct Tools(Rc<RefCell<Option<Registration>>>);

impl Tools {
    fn call(
        &self,
        browser: &Browser,
        method: &str,
        params: Value,
        done: impl FnOnce(Result<Value, String>) + 'static,
    ) {
        let Some(host) = browser.host() else {
            return done(Err("the browser page is gone".into()));
        };
        if self.0.borrow().is_none() {
            let registration = host.add_dev_tools_message_observer(Some(&mut Answers::new()));
            *self.0.borrow_mut() = registration;
        }
        let id = NEXT.get();
        NEXT.set(id + 1);
        PENDING.with_borrow_mut(|pending| pending.insert(id, Box::new(done)));
        let message = json!({"id": id, "method": method, "params": params}).to_string();
        if host.send_dev_tools_message(Some(message.as_bytes())) != 1
            && let Some(done) = PENDING.with_borrow_mut(|pending| pending.remove(&id))
        {
            done(Err(format!("Chromium did not take {method}")));
        }
    }
}

wrap_dev_tools_message_observer! {
    struct Answers;

    impl DevToolsMessageObserver {
        fn on_dev_tools_message(&self, _browser: Option<&mut cef::Browser>, message: Option<&[u8]>) -> c_int {
            let Some(message) = message.and_then(|m| serde_json::from_slice::<Value>(m).ok()) else {
                return 0;
            };
            let done = (message.get("id").and_then(Value::as_i64))
                .and_then(|id| PENDING.with_borrow_mut(|pending| pending.remove(&id)));
            if let Some(done) = done {
                done(match message.get("error") {
                    Some(error) => Err(error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("the DevTools call failed")
                        .to_owned()),
                    None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
                });
            }
            1
        }
    }
}

pub(super) fn run(tools: &Tools, browser: &Browser, on_screen: bool, request: Control) {
    let Control {
        request_id: id,
        action,
        params,
    } = request;
    match action.as_str() {
        "screenshot" | "element_screenshot" if !on_screen => reply(id, Err(OFF_SCREEN.into())),
        "screenshot" => capture(tools, browser, json!({"format": "png"}), id),
        "element_screenshot" => element_screenshot(tools, browser, &params, id),
        "print_page" => print_page(tools, browser, &params, id),
        "get_all_cookies" | "get_cookie" | "add_cookie" | "delete_cookie"
        | "delete_all_cookies" => cookies(tools, browser, &action, &params, id),
        _ => page_action(tools, browser, &action, &params, move |result| {
            reply(id, result)
        }),
    }
}

fn page_action(
    tools: &Tools,
    browser: &Browser,
    action: &str,
    params: &Map<String, Value>,
    done: impl FnOnce(Result<String, String>) + 'static,
) {
    let expression = format!("(async () => {{ {} }})()", action_script(action, params));
    let (tools_, browser_) = (tools.clone(), browser.clone());
    tools.call(browser, "Page.getFrameTree", json!({}), move |tree| {
        let frame = tree.and_then(|tree| {
            (tree["frameTree"]["frame"]["id"].as_str().map(str::to_owned))
                .ok_or_else(|| "the page has no main frame".to_owned())
        });
        let frame = match frame {
            Ok(frame) => frame,
            Err(why) => return done(Err(why)),
        };
        let (tools, browser) = (tools_.clone(), browser_.clone());
        let world = json!({"frameId": frame, "worldName": CONTROL_WORLD});
        tools_.call(&browser_, "Page.createIsolatedWorld", world, move |world| {
            let context = world.and_then(|world| {
                (world["executionContextId"].as_i64())
                    .ok_or_else(|| "the page has no isolated world".to_owned())
            });
            let context = match context {
                Ok(context) => context,
                Err(why) => return done(Err(why)),
            };
            let evaluate = json!({
                "expression": expression,
                "contextId": context,
                "awaitPromise": true,
                "returnByValue": true,
                "userGesture": true,
            });
            tools.call(&browser, "Runtime.evaluate", evaluate, move |evaluated| {
                done(evaluated.and_then(|evaluated| {
                    if let Some(details) = evaluated.get("exceptionDetails") {
                        return Err((details["exception"]["description"].as_str())
                            .or(details["text"].as_str())
                            .unwrap_or("the page script failed")
                            .to_owned());
                    }
                    let raw = (evaluated["result"]["value"].as_str())
                        .ok_or("browser script returned no result")?;
                    envelope(raw)
                }));
            });
        });
    });
}

fn capture(tools: &Tools, browser: &Browser, params: Value, id: String) {
    tools.call(browser, "Page.captureScreenshot", params, move |shot| {
        reply(id, shot.and_then(|shot| data(&shot, "image")));
    });
}

fn element_screenshot(tools: &Tools, browser: &Browser, params: &Map<String, Value>, id: String) {
    let (tools_, browser_) = (tools.clone(), browser.clone());
    page_action(
        tools,
        browser,
        "get_element_screenshot_rect",
        params,
        move |rect| {
            let rect = rect.and_then(|raw| {
                serde_json::from_str::<Value>(&raw)
                    .map_err(|why| format!("decode element screenshot rectangle: {why}"))
            });
            let rect = match rect {
                Ok(rect) => rect,
                Err(why) => return reply(id, Err(why)),
            };
            let (tools, browser) = (tools_.clone(), browser_.clone());
            tools_.call(
                &browser_,
                "Page.getLayoutMetrics",
                json!({}),
                move |metrics| {
                    let metrics = match metrics {
                        Ok(metrics) => metrics,
                        Err(why) => return reply(id, Err(why)),
                    };
                    let viewport = &metrics["cssVisualViewport"];
                    let number = |value: &Value| value.as_f64().unwrap_or(0.0);
                    let clip = json!({
                        "x": number(&rect["x"]) + number(&viewport["pageX"]),
                        "y": number(&rect["y"]) + number(&viewport["pageY"]),
                        "width": number(&rect["width"]),
                        "height": number(&rect["height"]),
                        "scale": 1,
                    });
                    capture(&tools, &browser, json!({"format": "png", "clip": clip}), id);
                },
            );
        },
    );
}

fn print_page(tools: &Tools, browser: &Browser, params: &Map<String, Value>, id: String) {
    let inches = |group: &str, key: &str, fallback: f64| {
        (params.get(group))
            .and_then(|g| g.get(key))
            .and_then(Value::as_f64)
            .unwrap_or(fallback)
            / 2.54
    };
    let pdf = json!({
        "paperWidth": inches("page", "width", 21.0),
        "paperHeight": inches("page", "height", 29.7),
        "marginTop": inches("margin", "top", 1.0),
        "marginRight": inches("margin", "right", 1.0),
        "marginBottom": inches("margin", "bottom", 1.0),
        "marginLeft": inches("margin", "left", 1.0),
        "landscape": params.get("orientation").and_then(Value::as_str) == Some("landscape"),
        "printBackground": true,
    });
    tools.call(browser, "Page.printToPDF", pdf, move |printed| {
        reply(id, printed.and_then(|printed| data(&printed, "PDF")));
    });
}

fn data(answer: &Value, what: &str) -> Result<String, String> {
    (answer["data"].as_str().map(str::to_owned))
        .ok_or_else(|| format!("browser {what} came back empty"))
}

fn page_url(browser: &Browser) -> String {
    (browser.main_frame())
        .map(|frame| CefString::from(&frame.url()).to_string())
        .unwrap_or_default()
}

fn cookies(
    tools: &Tools,
    browser: &Browser,
    action: &str,
    params: &Map<String, Value>,
    id: String,
) {
    let url = page_url(browser);
    if action == "add_cookie" {
        return add_cookie(tools, browser, &url, params, id);
    }
    let name = (params.get("name").and_then(Value::as_str))
        .filter(|name| !name.is_empty())
        .map(str::to_owned);
    if matches!(action, "get_cookie" | "delete_cookie") && name.is_none() {
        return reply(id, Err("name must be a non-empty string".into()));
    }
    let (action, tools_, browser_) = (action.to_owned(), tools.clone(), browser.clone());
    tools.call(
        browser,
        "Network.getCookies",
        json!({"urls": [url]}),
        move |all| {
            let all = match all {
                Ok(all) => all["cookies"].as_array().cloned().unwrap_or_default(),
                Err(why) => return reply(id, Err(why)),
            };
            let named = |cookie: &&Value| name.as_deref().is_none_or(|name| cookie["name"] == name);
            match action.as_str() {
                "get_all_cookies" => reply(
                    id,
                    Ok(Value::from(all.iter().map(cookie_value).collect::<Vec<_>>()).to_string()),
                ),
                "get_cookie" => reply(
                    id,
                    Ok((all.iter().find(named))
                        .map_or(Value::Null, cookie_value)
                        .to_string()),
                ),
                _ => {
                    let doomed: Vec<Value> = all.iter().filter(named).cloned().collect();
                    delete_cookies(&tools_, &browser_, doomed, id);
                }
            }
        },
    );
}

fn cookie_value(cookie: &Value) -> Value {
    let session = cookie["session"].as_bool().unwrap_or(false);
    json!({
        "name": cookie["name"],
        "value": cookie["value"],
        "path": cookie["path"],
        "domain": cookie["domain"].as_str().unwrap_or_default().trim_start_matches('.'),
        "secure": cookie["secure"],
        "httpOnly": cookie["httpOnly"],
        "sameSite": cookie.get("sameSite"),
        "expiry": (cookie["expires"].as_f64())
            .filter(|_| !session)
            .map(|expires| expires as i64),
    })
}

fn delete_cookies(tools: &Tools, browser: &Browser, doomed: Vec<Value>, id: String) {
    if doomed.is_empty() {
        return reply(id, Ok("null".into()));
    }
    let left = Rc::new(Cell::new(doomed.len()));
    let id = Rc::new(Cell::new(Some(id)));
    for cookie in doomed {
        let (left, id) = (left.clone(), id.clone());
        let delete = json!({
            "name": cookie["name"],
            "domain": cookie["domain"],
            "path": cookie["path"],
        });
        tools.call(browser, "Network.deleteCookies", delete, move |deleted| {
            left.set(left.get() - 1);
            match deleted {
                Err(why) => {
                    if let Some(id) = id.take() {
                        reply(id, Err(why));
                    }
                }
                Ok(_) if left.get() == 0 => {
                    if let Some(id) = id.take() {
                        reply(id, Ok("null".into()));
                    }
                }
                Ok(_) => {}
            }
        });
    }
}

fn add_cookie(
    tools: &Tools,
    browser: &Browser,
    url: &str,
    params: &Map<String, Value>,
    id: String,
) {
    let source = (params.get("cookie").and_then(Value::as_object)).unwrap_or(params);
    let text = |key: &str| source.get(key).and_then(Value::as_str);
    let Some(name) = text("name").filter(|name| !name.is_empty()) else {
        return reply(id, Err("name must be a non-empty string".into()));
    };
    let (host, _, _) = url_parts(url);
    if host.is_empty() {
        return reply(id, Err("current browser URL has no host".into()));
    }
    let mut cookie = json!({
        "name": name,
        "value": text("value").unwrap_or_default(),
        "path": text("path").unwrap_or("/"),
        "secure": source.get("secure").and_then(Value::as_bool).unwrap_or(false),
        "httpOnly": source.get("httpOnly").and_then(Value::as_bool).unwrap_or(false),
    });
    match text("domain") {
        Some(domain) if !domain_matches(&host, domain) => {
            return reply(
                id,
                Err("cookie domain does not match the current browser host".into()),
            );
        }
        Some(domain) => cookie["domain"] = Value::from(domain),
        None => cookie["url"] = Value::from(url),
    }
    if let Some(same_site) = text("sameSite") {
        cookie["sameSite"] = Value::from(same_site);
    }
    if let Some(expiry) = source.get("expiry").and_then(Value::as_f64) {
        cookie["expires"] = Value::from(expiry);
    }
    tools.call(browser, "Network.setCookie", cookie, move |set| {
        reply(
            id,
            set.and_then(|set| match set["success"].as_bool() {
                Some(false) => Err("set browser cookie: the cookie is not valid".into()),
                _ => Ok("null".into()),
            }),
        );
    });
}
