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
use super::super::drawing::{self, DRAW_WITHIN_SECONDS, NOT_DRAWN, SETTLED, TWO_FRAMES};
use super::super::mac::{CONTROL_WORLD, action_script, domain_matches, envelope, reply, url_parts};
use super::app;
use super::input::{self, Step};
use super::pages::Drawn;
use super::run;

/// The probe answer of a wait whose DevTools call failed, as when a navigation took the document.
const NOT_READY: &str = r#"{"ready":false}"#;

type Done = Box<dyn FnOnce(Result<Value, String>)>;
type Answer = Box<dyn FnOnce(Result<String, String>)>;
type Drew = Box<dyn FnOnce(Result<(), String>)>;

/// Settles once the page has painted, or has loaded with nothing to paint, and has drawn it. An
/// empty `about:blank` is where a restored tab or a popup starts, so only its paint counts.
const PAINTED: &str = "new Promise(drew => {
    const draw = () => requestAnimationFrame(() => requestAnimationFrame(() => drew(true)));
    new PerformanceObserver(draw).observe({ type: 'paint', buffered: true });
    if (location.href === 'about:blank') return;
    if (document.readyState === 'complete') draw();
    else addEventListener('load', draw, { once: true });
})";

thread_local! {
    /// The calls Chromium has not answered, by id, each with its browser.
    static PENDING: RefCell<HashMap<i64, (i32, Done)>> = RefCell::new(HashMap::new());
    static NEXT: Cell<i64> = const { Cell::new(1) };
    /// The browsers that an agent's input is on its way to, one entry per step.
    static ACTED_ON: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) };
}

/// Whether an agent acts on `browser` now. Its clicks reach Chromium's input handlers as the
/// person's do, before Chromium answers the call that made them.
pub(super) fn acts_on(browser: &Browser) -> bool {
    ACTED_ON.with_borrow(|acted_on| acted_on.contains(&browser.identifier()))
}

fn no_longer_acts_on(browser: &Browser) {
    ACTED_ON.with_borrow_mut(|acted_on| {
        if let Some(at) = acted_on.iter().position(|id| *id == browser.identifier()) {
            acted_on.swap_remove(at);
        }
    });
}

/// A page's line to Chrome's DevTools protocol, opened at its first call.
#[derive(Clone, Default)]
pub(super) struct Tools(Rc<RefCell<Option<Registration>>>);

impl Tools {
    pub(super) fn call(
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
        PENDING
            .with_borrow_mut(|pending| pending.insert(id, (browser.identifier(), Box::new(done))));
        let message = json!({"id": id, "method": method, "params": params}).to_string();
        if host.send_dev_tools_message(Some(message.as_bytes())) != 1
            && let Some((_, done)) = PENDING.with_borrow_mut(|pending| pending.remove(&id))
        {
            done(Err(format!("Chromium did not take {method}")));
        }
    }
}

/// Fails the calls a closed browser left unanswered, as a page whose script hangs does. They hold
/// the browser, and through it its profile.
pub(super) fn closed(browser: &Browser) {
    let gone = browser.identifier();
    let left: Vec<_> =
        PENDING.with_borrow_mut(|pending| (pending.extract_if(|_, (of, _)| *of == gone)).collect());
    for (_, (_, done)) in left {
        done(Err("the browser page is gone".into()));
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
            if let Some((_, done)) = done {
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

/// The verbs that need the page drawn: the captures, and input, which Chromium drops on a page
/// that is not drawing.
pub(super) fn draws(action: &str) -> bool {
    drawing::captures(action)
        || matches!(
            action,
            "click"
                | "click_element"
                | "type"
                | "send_keys_to_element"
                | "clear_element"
                | "perform_actions"
        )
}

/// Runs an agent's verb on a page. A verb that needs the page drawn runs once it has drawn two
/// frames, or fails when it draws none in time, so it never reports input the page dropped. With
/// `drawn`, an off-screen page settles before a capture ([`SETTLED`]), and draws for two frames
/// after input, so what the input changed reaches the page, as a scroll does on the frame after it.
pub(super) fn run(tools: &Tools, browser: &Browser, request: Control, drawn: Option<Drawn>) {
    let Control {
        request_id,
        action,
        params,
    } = request;
    let off_screen = drawn.is_some();
    let answer: Answer = Box::new(move |result| {
        drop(drawn);
        reply(request_id, result);
    });
    if !draws(&action) {
        return verb(tools, browser, &action, &params, answer);
    }
    let (tools_, browser_) = (tools.clone(), browser.clone());
    once_drawn(tools, browser, TWO_FRAMES, move |drew| match drew {
        Ok(()) if off_screen && drawing::captures(&action) => {
            let (tools, browser) = (tools_.clone(), browser_.clone());
            once_drawn(&tools_, &browser_, SETTLED, move |settled| match settled {
                Ok(()) => verb(&tools, &browser, &action, &params, answer),
                Err(why) => answer(Err(why)),
            });
        }
        Ok(()) if off_screen => {
            let (tools, browser) = (tools_.clone(), browser_.clone());
            let settled: Answer = Box::new(move |result| {
                once_drawn(&tools, &browser, TWO_FRAMES, move |_| answer(result));
            });
            verb(&tools_, &browser_, &action, &params, settled);
        }
        Ok(()) => verb(&tools_, &browser_, &action, &params, answer),
        Err(why) => answer(Err(why)),
    });
}

/// Answers once the page's first paint is drawn, or with an error when the page goes first.
pub(super) fn once_painted(
    tools: &Tools,
    browser: &Browser,
    done: impl FnOnce(Result<(), String>) + 'static,
) {
    evaluate(tools, browser, PAINTED.into(), false, move |painted| {
        done(painted.map(drop));
    });
}

/// Answers once the page has drawn `frames`, or with an error when it has not in time; frames that
/// come after the error change nothing.
fn once_drawn(
    tools: &Tools,
    browser: &Browser,
    frames: &str,
    done: impl FnOnce(Result<(), String>) + 'static,
) {
    let done: Rc<Cell<Option<Drew>>> = Rc::new(Cell::new(Some(Box::new(done))));
    let late = done.clone();
    run::after(DRAW_WITHIN_SECONDS, move || {
        if let Some(done) = late.take() {
            done(Err(NOT_DRAWN.into()));
        }
    });
    in_world(tools, browser, frames.into(), move |drew| {
        if let Some(done) = done.take() {
            done(drew.map(drop));
        }
    });
}

fn verb(
    tools: &Tools,
    browser: &Browser,
    action: &str,
    params: &Map<String, Value>,
    answer: Answer,
) {
    match action {
        "screenshot" => capture(tools, browser, json!({"format": "png"}), answer),
        "element_screenshot" => element_screenshot(tools, browser, params, answer),
        "print_page" => print_page(tools, browser, params, answer),
        "get_all_cookies" | "get_cookie" | "add_cookie" | "delete_cookie"
        | "delete_all_cookies" => cookies(tools, browser, action, params, answer),
        "wait_for" => wait_for(tools, browser, params, answer),
        _ => {
            app::forget_press();
            act(tools, browser, action, params, answer);
        }
    }
}

fn act(
    tools: &Tools,
    browser: &Browser,
    action: &str,
    params: &Map<String, Value>,
    answer: Answer,
) {
    match action {
        "click" | "click_element" => click(tools, browser, action == "click", params, answer),
        "type" => type_into(tools, browser, Aim::TypeOver, params, answer),
        "send_keys_to_element" => type_into(tools, browser, Aim::TypeAfter, params, answer),
        "clear_element" => clear(tools, browser, params, answer),
        "perform_actions" => perform_actions(tools, browser, params, answer),
        _ => page_action(tools, browser, action, params, answer),
    }
}

/// Runs an agent's `expression` as if the person had pressed something in the page.
pub(super) fn in_world(
    tools: &Tools,
    browser: &Browser,
    expression: String,
    done: impl FnOnce(Result<Value, String>) + 'static,
) {
    evaluate(tools, browser, expression, true, done);
}

/// Runs `expression` in the page's isolated world, where the page's own script cannot reach,
/// and answers with its value once any promise it gives settles.
pub(super) fn evaluate(
    tools: &Tools,
    browser: &Browser,
    expression: String,
    user_gesture: bool,
    done: impl FnOnce(Result<Value, String>) + 'static,
) {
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
                "userGesture": user_gesture,
            });
            tools.call(&browser, "Runtime.evaluate", evaluate, move |evaluated| {
                done(evaluated.and_then(|evaluated| {
                    if let Some(details) = evaluated.get("exceptionDetails") {
                        return Err((details["exception"]["description"].as_str())
                            .or(details["text"].as_str())
                            .unwrap_or("the page script failed")
                            .to_owned());
                    }
                    Ok(evaluated["result"]["value"].clone())
                }));
            });
        });
    });
}

fn page_action(
    tools: &Tools,
    browser: &Browser,
    action: &str,
    params: &Map<String, Value>,
    done: impl FnOnce(Result<String, String>) + 'static,
) {
    let expression = page_expression(action, params);
    in_world(tools, browser, expression, move |value| {
        done(value.and_then(unwrapped));
    });
}

fn wait_for(tools: &Tools, browser: &Browser, params: &Map<String, Value>, answer: Answer) {
    let expression = page_expression("wait_for", params);
    in_world(tools, browser, expression, move |value| {
        answer(value.map_or_else(|_| Ok(NOT_READY.into()), unwrapped));
    });
}

fn page_expression(action: &str, params: &Map<String, Value>) -> String {
    format!("(async () => {{ {} }})()", action_script(action, params))
}

fn unwrapped(value: Value) -> Result<String, String> {
    envelope(value.as_str().ok_or("browser script returned no result")?)
}

/// Runs `steps` in order through Chrome's protocol, waiting out each pause, and stops at the
/// first call Chrome refuses.
fn send(
    tools: &Tools,
    browser: &Browser,
    steps: Vec<Step>,
    done: impl FnOnce(Result<(), String>) + 'static,
) {
    next(
        tools.clone(),
        browser.clone(),
        steps.into_iter(),
        Box::new(done),
    );
}

fn next(
    tools: Tools,
    browser: Browser,
    mut steps: std::vec::IntoIter<Step>,
    done: Box<dyn FnOnce(Result<(), String>)>,
) {
    match steps.next() {
        None => done(Ok(())),
        Some(Step::Pause(ms)) => run::after(ms as f64 / 1000.0, move || {
            next(tools, browser, steps, done);
        }),
        Some(Step::Call(method, params)) => {
            let (tools_, browser_) = (tools.clone(), browser.clone());
            ACTED_ON.with_borrow_mut(|acted_on| acted_on.push(browser.identifier()));
            tools.call(&browser, method, params, move |answer| {
                no_longer_acts_on(&browser_);
                match answer {
                    Ok(_) => next(tools_, browser_, steps, done),
                    Err(why) => done(Err(why)),
                }
            });
        }
    }
}

/// What an agent's input does to the element it aims at.
#[derive(Clone, Copy, PartialEq)]
enum Aim {
    /// Clicks its centre, unless another element is on top there.
    Click,
    /// Moves from its centre.
    Origin,
    /// Types over its text.
    TypeOver,
    /// Types after its text.
    TypeAfter,
}

/// The element an agent's input aims at, found by the page script and scrolled into view: its
/// centre in the viewport, or, for typing, focused with its caret placed. A control that takes
/// its value whole, such as a date field or a select, is `filled` by the script and takes no keys.
fn target(
    tools: &Tools,
    browser: &Browser,
    params: &Map<String, Value>,
    aim: Aim,
    done: impl FnOnce(Result<Value, String>) + 'static,
) {
    let mut asked = Map::new();
    for key in ["selector", "element", "text"] {
        if let Some(value) = params.get(key) {
            asked.insert(key.into(), value.clone());
        }
    }
    match aim {
        Aim::Click => asked.insert("click".into(), true.into()),
        Aim::Origin => None,
        Aim::TypeOver => asked.insert("caret".into(), "all".into()),
        Aim::TypeAfter => asked.insert("caret".into(), "end".into()),
    };
    script_value(tools, browser, "input_target", &asked, done);
}

fn script_value(
    tools: &Tools,
    browser: &Browser,
    action: &str,
    params: &Map<String, Value>,
    done: impl FnOnce(Result<Value, String>) + 'static,
) {
    let action_ = action.to_owned();
    page_action(tools, browser, action, params, move |found| {
        done(found.and_then(|raw| {
            serde_json::from_str(&raw).map_err(|why| format!("decode the page's {action_}: {why}"))
        }));
    });
}

fn click(
    tools: &Tools,
    browser: &Browser,
    by_selector: bool,
    params: &Map<String, Value>,
    answer: Answer,
) {
    let (tools_, browser_) = (tools.clone(), browser.clone());
    target(tools, browser, params, Aim::Click, move |found| {
        let found = match found {
            Ok(found) => found,
            Err(why) => return answer(Err(why)),
        };
        let (Some(x), Some(y)) = (found["x"].as_f64(), found["y"].as_f64()) else {
            return answer(Err("the page script gave no point to click".into()));
        };
        send(&tools_, &browser_, input::click(x, y), move |sent| {
            answer(sent.map(|()| acted(&found, by_selector)));
        });
    });
}

fn type_into(
    tools: &Tools,
    browser: &Browser,
    aim: Aim,
    params: &Map<String, Value>,
    answer: Answer,
) {
    let text = (params.get("text").and_then(Value::as_str))
        .unwrap_or_default()
        .to_owned();
    let replaces = aim == Aim::TypeOver;
    let (tools_, browser_) = (tools.clone(), browser.clone());
    target(tools, browser, params, aim, move |found| {
        let found = match found {
            Ok(found) => found,
            Err(why) => return answer(Err(why)),
        };
        let steps = match (replaces, text.is_empty()) {
            _ if found["filled"] == true => Vec::new(),
            (true, true) => input::erase(),
            _ => input::typing(&text),
        };
        send(&tools_, &browser_, steps, move |sent| {
            answer(sent.map(|()| acted(&found, replaces)));
        });
    });
}

/// The answer WebKit's page script gives: the element for `click` and `type`, null for the
/// WebDriver verbs.
fn acted(found: &Value, names_element: bool) -> String {
    if names_element {
        json!({"success": true, "element": found["element"]}).to_string()
    } else {
        "null".into()
    }
}

fn clear(tools: &Tools, browser: &Browser, params: &Map<String, Value>, answer: Answer) {
    let (tools_, browser_) = (tools.clone(), browser.clone());
    target(tools, browser, params, Aim::TypeOver, move |found| {
        let steps = match found {
            Ok(found) if found["filled"] == true => Vec::new(),
            Ok(_) => input::erase(),
            Err(why) => return answer(Err(why)),
        };
        send(&tools_, &browser_, steps, move |sent| {
            answer(sent.map(|()| "null".into()));
        });
    });
}

fn perform_actions(tools: &Tools, browser: &Browser, params: &Map<String, Value>, answer: Answer) {
    let (tools_, browser_, params_) = (tools.clone(), browser.clone(), params.clone());
    let origins = input::origins(params).into_iter();
    locate(
        tools.clone(),
        browser.clone(),
        origins,
        HashMap::new(),
        move |points| match points.and_then(|points| input::actions(&params_, &points)) {
            Ok(steps) => send(&tools_, &browser_, steps, move |sent| {
                answer(sent.map(|()| "null".into()));
            }),
            Err(why) => answer(Err(why)),
        },
    );
}

/// The point of each origin an action chain moves or scrolls from, found in turn.
fn locate(
    tools: Tools,
    browser: Browser,
    mut ids: std::vec::IntoIter<String>,
    mut points: HashMap<String, (f64, f64)>,
    done: impl FnOnce(Result<HashMap<String, (f64, f64)>, String>) + 'static,
) {
    let Some(id) = ids.next() else {
        return done(Ok(points));
    };
    let element = (id != input::VIEW).then(|| id.clone());
    let (tools_, browser_) = (tools.clone(), browser.clone());
    let found = move |found: Result<Value, String>| {
        let point = found.and_then(|found| {
            (found["x"].as_f64().zip(found["y"].as_f64()))
                .ok_or_else(|| "the page script gave no point for an origin".to_owned())
        });
        match point {
            Ok(point) => {
                points.insert(id, point);
                locate(tools_, browser_, ids, points, done);
            }
            Err(why) => done(Err(why)),
        }
    };
    match element {
        Some(element) => {
            let params = Map::from_iter([("element".to_owned(), Value::from(element))]);
            target(&tools, &browser, &params, Aim::Origin, found);
        }
        None => script_value(&tools, &browser, "frame_centre", &Map::new(), found),
    }
}

fn capture(tools: &Tools, browser: &Browser, params: Value, answer: Answer) {
    tools.call(browser, "Page.captureScreenshot", params, move |shot| {
        answer(shot.and_then(|shot| data(&shot, "image")));
    });
}

fn element_screenshot(
    tools: &Tools,
    browser: &Browser,
    params: &Map<String, Value>,
    answer: Answer,
) {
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
                Err(why) => return answer(Err(why)),
            };
            let (tools, browser) = (tools_.clone(), browser_.clone());
            tools_.call(
                &browser_,
                "Page.getLayoutMetrics",
                json!({}),
                move |metrics| {
                    let metrics = match metrics {
                        Ok(metrics) => metrics,
                        Err(why) => return answer(Err(why)),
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
                    capture(
                        &tools,
                        &browser,
                        json!({"format": "png", "clip": clip}),
                        answer,
                    );
                },
            );
        },
    );
}

fn print_page(tools: &Tools, browser: &Browser, params: &Map<String, Value>, answer: Answer) {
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
        answer(printed.and_then(|printed| data(&printed, "PDF")));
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
    answer: Answer,
) {
    let url = page_url(browser);
    if action == "add_cookie" {
        return add_cookie(tools, browser, &url, params, answer);
    }
    let name = (params.get("name").and_then(Value::as_str))
        .filter(|name| !name.is_empty())
        .map(str::to_owned);
    if matches!(action, "get_cookie" | "delete_cookie") && name.is_none() {
        return answer(Err("name must be a non-empty string".into()));
    }
    let (action, tools_, browser_) = (action.to_owned(), tools.clone(), browser.clone());
    tools.call(
        browser,
        "Network.getCookies",
        json!({"urls": [url]}),
        move |all| {
            let all = match all {
                Ok(all) => all["cookies"].as_array().cloned().unwrap_or_default(),
                Err(why) => return answer(Err(why)),
            };
            let named = |cookie: &&Value| name.as_deref().is_none_or(|name| cookie["name"] == name);
            match action.as_str() {
                "get_all_cookies" => answer(Ok(Value::from(
                    all.iter().map(cookie_value).collect::<Vec<_>>(),
                )
                .to_string())),
                "get_cookie" => answer(Ok((all.iter().find(named))
                    .map_or(Value::Null, cookie_value)
                    .to_string())),
                _ => {
                    let doomed: Vec<Value> = all.iter().filter(named).cloned().collect();
                    delete_cookies(&tools_, &browser_, doomed, answer);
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

fn delete_cookies(tools: &Tools, browser: &Browser, doomed: Vec<Value>, answer: Answer) {
    if doomed.is_empty() {
        return answer(Ok("null".into()));
    }
    let left = Rc::new(Cell::new(doomed.len()));
    let answer = Rc::new(Cell::new(Some(answer)));
    for cookie in doomed {
        let (left, answer) = (left.clone(), answer.clone());
        let delete = json!({
            "name": cookie["name"],
            "domain": cookie["domain"],
            "path": cookie["path"],
        });
        tools.call(browser, "Network.deleteCookies", delete, move |deleted| {
            left.set(left.get() - 1);
            match deleted {
                Err(why) => {
                    if let Some(answer) = answer.take() {
                        answer(Err(why));
                    }
                }
                Ok(_) if left.get() == 0 => {
                    if let Some(answer) = answer.take() {
                        answer(Ok("null".into()));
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
    answer: Answer,
) {
    let source = (params.get("cookie").and_then(Value::as_object)).unwrap_or(params);
    let text = |key: &str| source.get(key).and_then(Value::as_str);
    let Some(name) = text("name").filter(|name| !name.is_empty()) else {
        return answer(Err("name must be a non-empty string".into()));
    };
    let (host, _, _) = url_parts(url);
    if host.is_empty() {
        return answer(Err("current browser URL has no host".into()));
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
            return answer(Err(
                "cookie domain does not match the current browser host".into()
            ));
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
        answer(set.and_then(|set| match set["success"].as_bool() {
            Some(false) => Err("set browser cookie: the cookie is not valid".into()),
            _ => Ok("null".into()),
        }));
    });
}
