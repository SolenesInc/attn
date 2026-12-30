import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { afterEach, beforeEach, describe, it } from "node:test";
import { Window } from "happy-dom";

const ELEMENT_KEY = "element-6066-11e4-a52e-4f735466cecf";
const SHADOW_KEY = "shadow-6066-11e4-a52e-4f735466cecf";
const RUNTIME = readFileSync(new URL("../../crates/attn-app/src/browser/runtime.js", import.meta.url), "utf8");

let window;
let document;

function runtime() {
  const value = window.__attnBrowser;
  if (!value) throw new Error("browser runtime was not installed");
  return value;
}

function counter(target, type) {
  const calls = [];
  target.addEventListener(type, (event) => calls.push(event));
  return calls;
}

function replace(object, name, implementation) {
  const calls = [];
  object[name] = (...args) => {
    calls.push(args);
    return implementation?.(...args);
  };
  return calls;
}

function keyPress(value) {
  return {
    actions: [{
      type: "key",
      id: "keyboard",
      actions: [
        { type: "keyDown", value },
        { type: "keyUp", value },
      ],
    }],
  };
}

function pointerClick(x, y) {
  return {
    actions: [{
      type: "pointer",
      id: "mouse",
      actions: [
        { type: "pointerMove", x, y },
        { type: "pointerDown", button: 0 },
        { type: "pointerUp", button: 0 },
      ],
    }],
  };
}

describe("browser runtime", () => {
  beforeEach(() => {
    window = new Window({
      settings: {
        enableJavaScriptEvaluation: true,
        enableIframePageLoading: true,
        suppressInsecureJavaScriptEnvironmentWarning: true,
      },
    });
    document = window.document;
    window.eval(RUNTIME);
  });

  afterEach(async () => {
    await window.happyDOM.close();
  });

  it("finds semantic targets and operates them through stable references", async () => {
    document.body.innerHTML = `
      <label>Search <input /></label>
      <button>Submit</button>
    `;

    const input = await runtime().execute("find_element", { using: "label", value: "Search" });
    const button = await runtime().execute("find_element", { using: "role", value: "button", name: "Submit" });

    await runtime().execute("send_keys_to_element", { element: input[ELEMENT_KEY], text: "attn" });
    await runtime().execute("click_element", { element: button[ELEMENT_KEY] });

    assert.equal(document.querySelector("input").value, "attn");
    assert.match(input[ELEMENT_KEY], /^attn-element-/);
  });

  it("refuses an element reference another page gave", async () => {
    document.body.innerHTML = "<button>Here</button>";
    const here = await runtime().execute("find_element", { using: "css", value: "button" });
    window.eval(RUNTIME);
    const there = await runtime().execute("find_element", { using: "css", value: "button" });

    assert.notEqual(here[ELEMENT_KEY], there[ELEMENT_KEY]);
    await assert.rejects(
      async () => runtime().execute("click_element", { element: here[ELEMENT_KEY] }),
      /stale element reference/,
    );
  });

  it("redacts passwords from snapshots without truncating typed input", async () => {
    document.body.innerHTML = `<input type="password" value="secret" />`;
    const input = document.querySelector("input");
    input.setSelectionRange(input.value.length, input.value.length);
    const inputRef = await runtime().execute("find_element", { using: "css", value: "input" });

    const snapshot = await runtime().execute("snapshot", {});
    await runtime().execute("send_keys_to_element", { element: inputRef[ELEMENT_KEY], text: "-more" });

    assert.equal(snapshot.elements[0]?.name, "");
    assert.equal(input.value, "secret-more");
  });

  it("finds elements inside shadow roots", async () => {
    const host = document.createElement("div");
    host.attachShadow({ mode: "open" }).innerHTML = "<button>Inside</button>";
    document.body.append(host);
    const hostRef = await runtime().execute("find_element", { using: "css", value: "div" });
    const shadowRef = await runtime().execute("get_element_shadow_root", { element: hostRef[ELEMENT_KEY] });
    const buttonRef = await runtime().execute("find_element_from_shadow", {
      shadow: shadowRef[SHADOW_KEY], using: "text", value: "Inside",
    });

    assert.match(shadowRef[SHADOW_KEY], /^attn-shadow-/);
    assert.match(buttonRef[ELEMENT_KEY], /^attn-element-/);
  });

  it("edits controls in a same-origin frame", async () => {
    const frame = document.createElement("iframe");
    document.body.append(frame);
    const frameDocument = frame.contentDocument;
    if (!frameDocument) throw new Error("frame document unavailable");
    frameDocument.body.innerHTML = "<label>Frame field <input></label><button>Frame button</button>";
    const frameRef = await runtime().execute("find_element", { using: "css", value: "iframe" });
    await runtime().execute("switch_to_frame", { id: frameRef });
    const inputRef = await runtime().execute("find_element", { using: "label", value: "Frame field" });
    await runtime().execute("send_keys_to_element", { element: inputRef[ELEMENT_KEY], text: "inside" });
    const input = frameDocument.querySelector("input");
    input.focus();
    await runtime().execute("perform_actions", keyPress("x"));

    const button = frameDocument.querySelector("button");
    const clicks = counter(button, "click");
    replace(frameDocument, "elementFromPoint", () => button);
    await runtime().execute("perform_actions", pointerClick(10, 10));

    assert.equal(input.value, "insidex");
    assert.equal(clicks.length, 1);
    assert.equal(frameDocument.activeElement, button);
    const scriptValue = await runtime().execute("execute_script", {
      script: "return document.querySelector('input').value;",
      args: [],
    });
    assert.equal(scriptValue, "insidex");
    await runtime().execute("switch_to_parent_frame", {});
  });

  it("keeps history navigation on the top-level page after switching frames", async () => {
    const frame = document.createElement("iframe");
    document.body.append(frame);
    const frameRef = await runtime().execute("find_element", { using: "css", value: "iframe" });
    await runtime().execute("switch_to_frame", { id: frameRef });
    const topBack = replace(window.history, "back");
    const topForward = replace(window.history, "forward");
    const frameBack = replace(frame.contentWindow.history, "back");
    const frameForward = replace(frame.contentWindow.history, "forward");

    await runtime().execute("back", {});
    await runtime().execute("forward", {});

    assert.equal(topBack.length, 1);
    assert.equal(topForward.length, 1);
    assert.equal(frameBack.length, 0);
    assert.equal(frameForward.length, 0);
  });

  it("applies Enter default behavior to the focused form control", async () => {
    document.body.innerHTML = `<form><input name="query" /></form>`;
    const input = document.querySelector("input");
    const submits = counter(document.querySelector("form"), "submit");
    document.querySelector("form").addEventListener("submit", (event) => event.preventDefault());
    input.focus();

    await runtime().execute("perform_actions", keyPress("Enter"));

    assert.equal(submits.length, 1);
  });

  it("keeps pointer coordinates across action ticks", async () => {
    document.body.innerHTML = `<button>Target</button>`;
    const button = document.querySelector("button");
    const clicks = counter(button, "click");
    replace(document, "elementFromPoint", (x, y) => (x === 40 && y === 30 ? button : null));

    await runtime().execute("perform_actions", pointerClick(40, 30));

    assert.equal(clicks.length, 1);
    assert.equal(document.activeElement, button);
  });

  it("focuses clicked controls before subsequent keyboard actions", async () => {
    document.body.innerHTML = `<input value="" />`;
    const input = document.querySelector("input");
    const inputRef = await runtime().execute("find_element", { using: "css", value: "input" });

    await runtime().execute("click_element", { element: inputRef[ELEMENT_KEY] });
    await runtime().execute("perform_actions", keyPress("x"));

    assert.equal(document.activeElement, input);
    assert.equal(input.value, "x");
  });

  it("does not insert printable keys while a command modifier is held", async () => {
    document.body.innerHTML = `<input value="seed" />`;
    const input = document.querySelector("input");
    input.focus();

    await runtime().execute("perform_actions", {
      actions: [{
        type: "key",
        id: "keyboard",
        actions: [
          { type: "keyDown", value: "Control" },
          { type: "keyDown", value: "a" },
          { type: "keyUp", value: "a" },
          { type: "keyUp", value: "Control" },
        ],
      }],
    });

    assert.equal(input.value, "seed");
  });

  it("readies the target of real input: the field to type over or after, or the point to click", async () => {
    document.body.innerHTML = `<input value="seed" /><textarea>one</textarea><button>Go</button>`;
    const [input, textarea, button] = document.body.children;
    const ref = async (selector) => (await runtime().execute("find_element", { using: "css", value: selector }))[ELEMENT_KEY];
    const cases = [
      { params: { selector: "input", caret: "all" }, element: input, selected: [0, 4] },
      { params: { element: await ref("textarea"), caret: "end" }, element: textarea, selected: [3, 3] },
    ];
    for (const { params, element, selected } of cases) {
      const found = await runtime().execute("input_target", params);
      assert.equal(document.activeElement, element, JSON.stringify(params));
      assert.deepEqual([element.selectionStart, element.selectionEnd], selected, JSON.stringify(params));
      assert.match(found.element[ELEMENT_KEY], /^attn-element-/);
      assert.equal(found.filled, false);
    }

    replace(button, "getBoundingClientRect", () => ({ left: 10, top: 20, right: 30, bottom: 60 }));
    const hits = replace(document, "elementFromPoint", () => button);
    const point = await runtime().execute("input_target", { selector: "button", click: true });
    assert.deepEqual([point.x, point.y], [20, 40]);
    assert.deepEqual(hits, [[20, 40]]);
    assert.notEqual(document.activeElement, button);

    const banner = document.createElement("div");
    banner.id = "cookie-banner";
    document.body.append(banner);
    replace(document, "elementFromPoint", () => banner);
    await assert.rejects(async () => runtime().execute("input_target", { selector: "button", click: true }), /<div#cookie-banner> is on top/);
    const origin = await runtime().execute("input_target", { selector: "button" });
    assert.deepEqual([origin.x, origin.y], [20, 40]);

    await assert.rejects(async () => runtime().execute("input_target", { selector: "button", caret: "all" }), /element is not editable/);
    await assert.rejects(async () => runtime().execute("input_target", { selector: "#missing" }), /no such element: css=#missing/);
  });

  it("aims a click inside the target, however its boxes are laid out", async () => {
    document.body.innerHTML = `<a id="wrapped">release notes</a><a id="card"><div>Card</div></a><div id="host"><span>Save</span></div>`;
    const [wrapped, card, host] = document.body.children;
    const shadow = host.attachShadow({ mode: "open" });
    shadow.innerHTML = `<button><slot></slot></button>`;
    Object.defineProperty(host.firstElementChild, "assignedSlot", { value: shadow.querySelector("slot") });
    const rect = (left, top, width, height) => ({ left, top, width, height, right: left + width, bottom: top + height });
    replace(wrapped, "getClientRects", () => [rect(200, 10, 100, 20), rect(0, 30, 50, 20)]);
    replace(wrapped, "getBoundingClientRect", () => rect(0, 10, 300, 40));
    replace(card, "getClientRects", () => [rect(0, 60, 0, 0)]);
    replace(card.firstElementChild, "getClientRects", () => [rect(0, 60, 100, 40)]);
    const button = shadow.querySelector("button");
    replace(button, "getClientRects", () => [rect(0, 100, 80, 20)]);
    const reference = (await runtime().execute("execute_script", {
      script: "return document.querySelector('#host').shadowRoot.querySelector('button')",
    }))[ELEMENT_KEY];
    const cases = [
      { params: { selector: "#wrapped" }, point: [250, 20], hit: wrapped },
      { params: { selector: "#card" }, point: [50, 80], hit: card.firstElementChild },
      { params: { element: reference }, point: [40, 110], hit: host.firstElementChild },
    ];
    for (const { params, point, hit } of cases) {
      const hits = replace(document, "elementFromPoint", () => hit);
      const found = await runtime().execute("input_target", { ...params, click: true });
      assert.deepEqual([[found.x, found.y], hits], [point, [point]], JSON.stringify(params));
    }
  });

  it("fills a control that takes its value whole, and refuses a value it cannot take", async () => {
    document.body.innerHTML = `<input type="date" /><input type="color" /><input type="range" />`
      + `<select><option value="">Pick</option><option value="us">United States</option><option value="uk">United Kingdom</option></select>`;
    const cases = [
      { selector: "[type=date]", text: "2026-12-17" },
      { selector: "[type=color]", text: "#ff0000" },
      { selector: "[type=range]", text: "80" },
      { selector: "select", text: "uk" },
    ];
    for (const { selector, text } of cases) {
      const element = document.querySelector(selector);
      const changes = counter(element, "change");
      const found = await runtime().execute("input_target", { selector, caret: "all", text });
      assert.deepEqual([found.filled, element.value, changes.length], [true, text, 1], selector);
    }
    Object.defineProperty(window, "CSS", { value: { supports: (property, value) => value !== "banana" } });
    for (const [selector, text] of [["[type=date]", "tomorrow"], ["[type=color]", "banana"], ["[type=range]", "500"], ["select", "United States"]]) {
      const element = document.querySelector(selector);
      const kept = element.value;
      const changes = counter(element, "change");
      await assert.rejects(async () => runtime().execute("input_target", { selector, caret: "all", text }), /takes no value/);
      assert.deepEqual([element.value, changes.length], [kept, 0], selector);
    }
    await runtime().execute("input_target", { selector: "select", caret: "all" });
    assert.equal(document.querySelector("select").value, "");
  });

  it("refuses to ready a field whose keys would go elsewhere or change nothing", async () => {
    document.body.innerHTML = `<input id="user" value="alice" /><input id="unfocusable" /><input id="fixed" readonly />`;
    const [user, unfocusable] = document.body.children;
    replace(unfocusable, "focus");
    user.focus();
    for (const caret of ["all", "end"]) {
      await assert.rejects(async () => runtime().execute("input_target", { selector: "#unfocusable", caret }), /cannot take focus/);
      await assert.rejects(async () => runtime().execute("input_target", { selector: "#fixed", caret }), /read-only/);
    }
    document.body.insertAdjacentHTML("beforeend", `<select><option value="us">US</option><option value="uk">UK</option></select>`);
    const select = document.querySelector("select");
    replace(select, "focus");
    await assert.rejects(async () => runtime().execute("input_target", { selector: "select", caret: "all", text: "uk" }), /cannot take focus/);
    assert.equal(select.value, "us");
  });

});
