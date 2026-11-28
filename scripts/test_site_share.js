#!/usr/bin/env node
"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const vm = require("node:vm");

const sourcePath = process.argv[2];
if (!sourcePath) throw new Error("usage: node test_site_share.js <inline-script.js>");
const source = fs.readFileSync(sourcePath, "utf8");

function makeButton(label) {
  const listeners = {};
  const classes = new Set();
  return {
    textContent: label,
    dataset: {},
    listeners,
    classList: {
      add(name) { classes.add(name); },
      remove(name) { classes.delete(name); },
      toggle() {},
      contains(name) { return classes.has(name); },
    },
    setAttribute() {},
    addEventListener(name, callback) { listeners[name] = callback; },
  };
}

function makeEnvironment(share, copySucceeds = true) {
  const shareButton = makeButton("Share this page");
  const themeButton = makeButton("");
  const copyStatus = { textContent: "" };
  const siteHead = makeButton("");
  const ids = {
    "theme-toggle": themeButton,
    "site-head": siteHead,
    "copy-status": copyStatus,
    "share-page": shareButton,
  };
  let textarea;
  let copiedText = "";
  const document = {
    title: "dcode — a coding agent you can audit",
    documentElement: { dataset: { theme: "light" }, style: {}, classList: { add() {} } },
    body: { appendChild() {} },
    getElementById(id) { return ids[id] || null; },
    querySelector() { return null; },
    querySelectorAll(selector) {
      if (selector === 'meta[name="theme-color"]') return [{ setAttribute() {} }];
      return [];
    },
    createElement(tag) {
      assert.equal(tag, "textarea");
      textarea = { value: "", style: {}, setAttribute() {}, select() {}, remove() {} };
      return textarea;
    },
    execCommand(command) {
      assert.equal(command, "copy");
      copiedText = textarea ? textarea.value : "";
      return copySucceeds;
    },
    dispatchEvent() {},
  };
  const window = {
    matchMedia() { return { matches: false }; },
    localStorage: { getItem() { return null; }, setItem() {} },
    scrollY: 0,
    isSecureContext: false,
    location: { href: "https://dikaofcx.github.io/dcode/" },
    addEventListener() {},
    setTimeout(callback) { return { callback }; },
    clearTimeout() {},
  };
  const navigator = share ? { share } : {};
  vm.runInNewContext(source, { document, window, navigator, CustomEvent: function CustomEvent() {} });
  return { shareButton, copyStatus, window, copiedText: () => copiedText };
}

function flushPromises() {
  return new Promise((resolve) => setImmediate(resolve));
}

(async function main() {
  let sharedData;
  const native = makeEnvironment((data) => {
    sharedData = data;
    return Promise.resolve();
  });
  native.shareButton.listeners.click();
  await flushPromises();
  assert.equal(sharedData.url, native.window.location.href);
  assert.equal(sharedData.title, "dcode — a coding agent you can audit");
  assert.equal(native.shareButton.textContent, "Shared");
  assert.equal(native.copyStatus.textContent, "Share completed.");

  const fallback = makeEnvironment(null);
  fallback.shareButton.listeners.click();
  await flushPromises();
  assert.equal(fallback.copiedText(), fallback.window.location.href);
  assert.equal(fallback.shareButton.textContent, "Link copied");
  assert.equal(fallback.copyStatus.textContent, "Page link copied to clipboard.");

  const rejected = makeEnvironment(() => Promise.reject(new Error("share unavailable")));
  rejected.shareButton.listeners.click();
  await flushPromises();
  assert.equal(rejected.copiedText(), rejected.window.location.href);
  assert.equal(rejected.shareButton.textContent, "Link copied");

  const cancelled = makeEnvironment(() => Promise.reject(Object.assign(new Error("cancelled"), { name: "AbortError" })));
  cancelled.shareButton.listeners.click();
  await flushPromises();
  assert.equal(cancelled.shareButton.textContent, "Share this page");
  assert.equal(cancelled.copyStatus.textContent, "Share cancelled.");
  assert.equal(cancelled.copiedText(), "");

  const copyFailure = makeEnvironment(null, false);
  copyFailure.shareButton.listeners.click();
  await flushPromises();
  assert.equal(copyFailure.shareButton.textContent, "failed");
  assert.equal(copyFailure.copyStatus.textContent, "Copy failed. Select and copy the command manually.");

  console.log("Share behavior passed: native share, clipboard fallback, rejected share, cancel, and copy failure.");
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
