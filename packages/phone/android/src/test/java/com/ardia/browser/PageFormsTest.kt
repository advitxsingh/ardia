package com.ardia.browser

import java.io.File
import java.util.concurrent.TimeUnit
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PageFormsTest {
    private val timers = mutableListOf<Runnable>()
    private val forms = PageForms { _, task -> timers += task }
    private val told = mutableListOf<String>()
    private val answers = mutableListOf<PostedForm?>()
    private val target = "https://shop.example/export"
    private val urlencoded = "application/x-www-form-urlencoded"

    private fun say(text: String, frame: String = "top", origin: String = "https://shop.example") =
        forms.heard(PageForms.PREFIX + text, origin, frame) { told += it }

    private fun ask(): String {
        forms.requested(target, "POST")
        say("posts $target")
        forms.formFor(target, "https://shop.example/") { answers += it }
        return told.last().split(' ')[1]
    }

    @Test
    fun aPostedDownloadGetsItsFormOnceWithTheFramesOwnOrigin() {
        val token = ask()
        say("form $token $urlencoded a=1", frame = "ad", origin = "https://ad.example")
        assertTrue(answers.isEmpty())
        say("form $token $urlencoded a=1 b")
        say("form $token $urlencoded a=2")
        timers.forEach { it.run() }
        forms.reset()
        val form = answers.single()!!
        assertEquals("a=1 b", String(form.body))
        assertEquals("https://shop.example", form.origin)
        assertEquals("https://shop.example/", form.page)
    }

    @Test
    fun silenceTeardownAndASecondDownloadEachAnswerExactlyOnce() {
        ask()
        forms.formFor(target, null) { answers += it }
        assertEquals(1, answers.size)
        timers.forEach { it.run() }
        assertEquals(2, answers.size)
        ask()
        forms.reset()
        timers.forEach { it.run() }
        assertEquals(listOf(null, null, null), answers)
    }

    @Test
    fun aLaterGetToTheSameAddressIsNotAPost() {
        forms.requested(target, "POST")
        say("posts $target")
        forms.requested("$target#top", "GET")
        forms.formFor(target, null) { answers += it }
        assertEquals(listOf(null), answers)
        assertTrue(told.isEmpty())
    }

    @Test
    fun everySharedHostileValueLeavesTheHeadersClean() {
        val hostile = SharedHostileInputs.strings()
        assertTrue("the shared list loaded", hostile.size > 50)
        for ((_, value) in hostile) {
            say(value)
            say("posts $value")
            say("form $value $urlencoded x")
            val token = ask()
            say("form $token $value x")
            timers.forEach { it.run() }
        }
        assertEquals(hostile.size, answers.size)
        assertTrue(answers.filterNotNull().all { form -> (form.contentType + form.origin).none { it < ' ' || it > '~' } })
        val token = ask()
        say("form $token $urlencoded ${"x".repeat(PageForms.MAX_BODY_CHARS + 1)}")
        assertNull(answers.last())
    }

    @Test
    fun aFrameWithAnOpaqueOriginIsNeverAsked() {
        forms.requested(target, "POST")
        say("posts $target", origin = "null")
        forms.formFor(target, null) { answers += it }
        assertEquals(listOf(null), answers)
        assertTrue(told.isEmpty())
    }

    @Test
    fun anAddressTwoFramesPostedToGetsNoForm() {
        for (origin in listOf("https://shop.example", "null")) {
            forms.requested(target, "POST")
            say("posts $target")
            say("posts $target", frame = "ad", origin = origin)
            forms.formFor(target, null) { answers += it }
            assertNull(answers.last())
            assertTrue(told.isEmpty())
        }
        say("bye", frame = "ad")
        ask()
        assertEquals(1, told.size)
    }

    private fun newTab(isOpened: () -> Boolean = { true }) = PageForms(opener = { forms.takeIf { isOpened() } }) { _, task -> timers += task }

    private fun PageForms.posts() = requested(target, "POST")

    private fun PageForms.getsForm(vararg others: PageForms): Boolean {
        val asked = told.size
        formFor(target, null, "https://shop.example/orders", listOf(forms, *others)) { answers += it }
        if (told.size > asked) say("form ${told.last().split(' ')[1]} $urlencoded a=1")
        return answers.last()?.also { assertEquals("https://shop.example/orders", it.page) } != null
    }

    @Test
    fun aNewTabGetsOnlyTheFormItsOwnPostFollowed() {
        for (isLaterFirst in listOf(false, true)) {
            val first = newTab()
            val second = newTab()
            say("posts $target")
            first.posts()
            say("bye")
            say("posts $target")
            second.posts()
            val got = (if (isLaterFirst) listOf(second, first) else listOf(first, second)).associateWith { it.getsForm() }
            assertEquals(mapOf(first to false, second to true), got)
        }
    }

    @Test
    fun twoPostsAfterOneNamingGiveNeitherTheForm() {
        for (isLaterFirst in listOf(false, true)) {
            for (other in listOf(newTab(), forms)) {
                val tab = newTab()
                say("posts $target")
                for (page in if (isLaterFirst) listOf(other, tab) else listOf(tab, other)) page.posts()
                assertEquals(false, tab.getsForm())
                assertEquals(false, other.getsForm())
            }
            forms.posts()
            say("posts $target")
            val claimer = newTab()
            claimer.posts()
            assertEquals(false, forms.getsForm())
            assertEquals(true, claimer.getsForm())
            val closed = newTab()
            val tab = newTab()
            say("posts $target")
            closed.posts()
            say("posts $target", frame = "inner")
            tab.posts()
            say("bye", frame = "inner")
            assertEquals(false, tab.getsForm())
        }
    }

    @Test
    fun aThirdWindowOrALateMessageLeavesTheNewTabWithoutAForm() {
        val tab = newTab()
        val third = PageForms { _, task -> timers += task }
        say("posts $target")
        third.heard("${PageForms.PREFIX}posts $target", "https://shop.example", "third") {}
        tab.posts()
        assertEquals(false, tab.getsForm(third))
        tab.posts()
        say("posts $target")
        assertEquals(false, tab.getsForm())
    }

    @Test
    fun aTabThatShowedAPageLeavesTheNextOneItsForm() {
        var isOpened = true
        val preview = newTab { isOpened }
        say("posts $target")
        preview.posts()
        isOpened = false
        say("posts $target")
        val tab = newTab()
        tab.posts()
        preview.posts()
        assertEquals(false, preview.getsForm())
        assertEquals(true, tab.getsForm())
    }

    @Test
    fun uploadedBytesArriveUnchangedAndOnlyWithinTheirLimit() {
        val every = ByteArray(256) { it.toByte() }
        fun answer(token: String, body: ByteArray, frame: String = "top", origin: String = "https://shop.example") =
            forms.heardBytes("${PageForms.PREFIX}form $token ".toByteArray() + body, origin, frame)
        val token = ask()
        assertEquals(PageForms.MAX_FILES_BODY_BYTES.toString(), told.last().split(' ')[4])
        answer(token, every, frame = "ad")
        answer(token, every, origin = "null")
        forms.heardBytes(every, "https://shop.example", "top")
        forms.heardBytes(ByteArray(0), "https://shop.example", "top")
        for ((_, value) in SharedHostileInputs.strings()) forms.heardBytes(value.toByteArray(), "https://shop.example", "top")
        answer(token, ByteArray(PageForms.MAX_FILES_BODY_BYTES + 1))
        assertTrue(answers.isEmpty())
        answer(token, every)
        assertTrue(every.contentEquals(answers.single()!!.body))
        assertTrue(answers.single()!!.contentType.startsWith("multipart/form-data; boundary=----ArdiaForm"))
    }

    @Test
    fun aFormWithFilesGetsLongerToAnswer() {
        val waits = mutableListOf<Long>()
        val timed = PageForms({ false }) { delay, _ -> waits += delay }
        for (end in listOf("", " files", " file")) {
            timed.requested(target, "POST")
            timed.heard("${PageForms.PREFIX}posts $target$end", "https://shop.example", "top") { told += it }
            timed.formFor(target, null) { answers += it }
        }
        assertEquals(listOf(PageForms.ANSWER_MILLIS, PageForms.FILES_ANSWER_MILLIS), waits)
        assertTrue(told.all { it.endsWith(" 0") })
    }

    @Test
    fun equalMultipartFormsCompareEqualAndEachAddressHasItsOwnBoundary() {
        repeat(2) { say("form ${ask()} multipart/form-data same") }
        assertEquals(answers[0], answers[1])
        val boundary = told.last().split(' ')[3]
        assertEquals("multipart/form-data; boundary=$boundary", answers[0]!!.contentType)
        forms.requested("$target/2", "POST")
        say("posts $target/2")
        forms.formFor("$target/2", null) { answers += it }
        assertNotEquals(boundary, told.last().split(' ')[3])
    }

    @Test
    fun theScriptSendsWhatTheBrowserPosted() {
        val folder = kotlin.io.path.createTempDirectory("page-forms-script").toFile()
        try {
            val script = File(folder, "script.js").apply { writeText(PageForms.script) }
            val drive = File(folder, "drive.js").apply { writeText(driver) }
            val process = ProcessBuilder("node", drive.absolutePath, script.absolutePath).redirectErrorStream(true).start()
            val output = process.inputStream.bufferedReader().readText()
            assertTrue("node finished", process.waitFor(30, TimeUnit.SECONDS))
            assertEquals(output, 0, process.exitValue())
            val seen = JSONObject(output.trim().lines().last())
            assertEquals("$urlencoded a=1%0D%0A2&caf%C3%A9=x+%26+y&go=1", seen.getString("clicked"))
            assertEquals("$urlencoded a=1", seen.getString("scripted"))
            assertEquals("$urlencoded a=1", seen.getString("overridden"))
            assertEquals("", seen.getString("plainText"))
            assertEquals("", seen.getString("overriddenToGet"))
            assertEquals("", seen.getString("plainGet"))
            assertEquals("", seen.getString("tooLarge"))
            assertEquals("", seen.getString("unreadable"))
            assertEquals("$urlencoded month=1", seen.getString("shadowClicked"))
            assertEquals("$urlencoded month=1", seen.getString("shadowScripted"))
            assertEquals("$urlencoded month=2", seen.getString("newTabTwice"))
            assertEquals(
                "ardiaForm:form tok --edge\r\nContent-Disposition: form-data; name=\"file\"; filename=\"x%22.bin\"\r\nContent-Type: image/png\r\n\r\n\u0000\u00ff\r\n--edge--\r\n",
                seen.getString("withFile"),
            )
            assertEquals("", seen.getString("afterLeaving"))
            assertEquals("", seen.getString("askedTwice"))
            for (name in listOf("editedThenBuilt", "otherBuilt", "otherBuiltAfterSubmit", "builtInHandler", "keptAndEdited", "editedByLastListener")) {
                val edit = if (name == "editedByLastListener") "&x=9" else ""
                assertEquals(name, "$urlencoded month=1$edit", seen.getString(name))
            }
            for (name in listOf("onlyBuilt", "editedBeforeTheCopy", "twoTargets")) assertEquals(name, "", seen.getString(name))
            assertEquals("[true,\"TypeError\",[1,2]]", seen.getJSONArray("wrapper").toString())
            val edge = "--edge"
            assertEquals(
                "multipart/form-data $edge\r\nContent-Disposition: form-data; name=\"a%22%0D%0Ab\"\r\n\r\n1\r\n2\r\n" +
                    "$edge\r\nContent-Disposition: form-data; name=\"none\"; filename=\"\"\r\nContent-Type: application/octet-stream\r\n\r\n\r\n$edge--\r\n",
                seen.getString("multipart"),
            )
        } finally {
            folder.deleteRecursively()
        }
    }

    private val driver = """
const vm = require("vm");
const fs = require("fs");
const posted = [];
const heard = [];
let listeners = [];
let timers = [];
let received = null;
const fields = new WeakMap();
class ShadowRoot {
  listeners = [];
  addEventListener(type, run, options) { this.listeners.push({ type, run, capture: options === true, once: Boolean(options && options.once) }); }
}
class HTMLFormElement {
  getRootNode() { return fields.get(this).root; }
  submit(...given) {
    if (!fields.has(this)) throw new TypeError("Illegal invocation");
    received = given;
    build(this);
    return received;
  }
}
for (const name of ["method", "action", "enctype", "acceptCharset", "target"]) Object.defineProperty(HTMLFormElement.prototype, name, { get() { return fields.get(this)[name]; } });
const listen = (type, run, options) => listeners.push({ type, run, capture: options === true, once: Boolean(options && options.once) });
const context = {
  ardiaPage: { postMessage: (text) => posted.push(text), addEventListener: (type, listener) => heard.push(listener) },
  document: { characterSet: "UTF-8" },
  addEventListener: listen,
  setTimeout: (run) => timers.push(run),
  HTMLFormElement, URLSearchParams, ShadowRoot, Blob,
};
context.window = context;
vm.createContext(context);
vm.runInContext(fs.readFileSync(process.argv[2], "utf8"), context);
const url = "https://a.example/export";
const form = (given) => {
  const made = new HTMLFormElement();
  fields.set(made, { method: "post", action: url + "#top", enctype: "application/x-www-form-urlencoded", acceptCharset: "", target: "", entries: [["month", "1"]], ...given });
  return made;
};
const fire = (event) => {
  const root = event.target && fields.get(event.target).root;
  event.currentTarget = root || context;
  for (const capture of [true, false]) {
    event.eventPhase = capture ? 1 : 3;
    for (const listener of (root ? root.listeners : listeners).filter((one) => one.type === event.type && one.capture === capture)) {
      if (listener.once && root) root.listeners = root.listeners.filter((one) => one !== listener);
      if (listener.once) listeners = listeners.filter((one) => one !== listener);
      listener.run(event);
    }
  }
  event.eventPhase = 0;
};
const build = (target) => {
  const formData = new FormData();
  for (const [name, value] of fields.get(target).entries) formData.append(name, value);
  fire({ type: "formdata", isTrusted: true, target, formData });
  return formData;
};
const tasks = () => { for (const run of timers.splice(0)) run(); };
const click = (target, submitter = null, handler = () => {}) => {
  const event = { type: "submit", isTrusted: true, target, submitter, defaultPrevented: false };
  listen("submit", handler, { once: true });
  fire(event);
  return build(target);
};
const ask = (limit = 1000) => {
  tasks();
  posted.length = 0;
  heard.forEach((listener) => listener({ data: "ardiaForm:ask tok " + url + " edge " + limit }));
  return (posted[0] || "ardiaForm:form tok").slice("ardiaForm:form tok".length).slice(1);
};
const button = (given) => ({ formMethod: "", formEnctype: "", formAction: "https://a.example/page", hasAttribute: (name) => name in given, ...given });
const a = [["a", "1"]];
const seen = {};
click(form({ entries: [["a", "1\n2"], ["caf\u00e9", "x & y"], ["go", "1"]] }), button({}));
seen.clicked = ask();
seen.askedTwice = ask();
form({ entries: a }).submit();
seen.scripted = ask();
click(form({ method: "get", action: "https://a.example/other", enctype: "multipart/form-data", entries: a }), button({ formaction: "", formAction: url, formMethod: "post", formEnctype: "application/x-www-form-urlencoded" }));
seen.overridden = ask();
form({ enctype: "text/plain" }).submit();
seen.plainText = ask();
click(form({}), button({ formMethod: "get" }));
seen.overriddenToGet = ask();
form({ method: "get" }).submit();
seen.plainGet = ask();
form({ enctype: "multipart/form-data", entries: [["a\"\nb", "1\r2"], ["none", new File([], "")]] }).submit();
seen.multipart = ask();
const root = new ShadowRoot();
fire({ type: "click", isTrusted: true, composedPath: () => [root, context] });
fire({ type: "click", isTrusted: true, composedPath: () => [root, context] });
click(form({ root }));
seen.shadowClicked = ask();
form({ root: new ShadowRoot() }).submit();
seen.shadowScripted = ask();
click(form({ target: "_blank" }));
click(form({ target: "_blank", entries: [["month", "2"]] }));
seen.newTabTwice = ask();
form({}).submit();
fire({ type: "pagehide" });
seen.afterLeaving = ask();
const other = form({ entries: [["action", "delete-all"]] });
const edited = form({});
const edit = (value) => { fields.get(edited).entries = [["month", value]]; };
click(edited);
tasks();
edit("UNSENT");
build(edited);
seen.editedThenBuilt = ask();
click(form({}));
build(other);
seen.otherBuilt = ask();
form({}).submit();
build(other);
seen.otherBuiltAfterSubmit = ask();
click(edited, null, () => { build(edited); edit("1"); });
seen.builtInHandler = ask();
const kept = click(form({}));
tasks();
kept.append("late", "1");
seen.keptAndEdited = ask();
click(form({})).append("late", "1");
seen.editedBeforeTheCopy = ask();
listen("formdata", (event) => event.formData.append("x", "9"), { once: true });
form({}).submit();
seen.editedByLastListener = ask();
build(edited);
seen.onlyBuilt = ask();
click(form({ target: "one" }));
click(form({ target: "two" }));
seen.twoTargets = ask();
let refused = "";
try { HTMLFormElement.prototype.submit.call({}); } catch (error) { refused = error.name; }
const answer = form({}).submit(1, 2);
seen.wrapper = [answer === received, refused, answer];
const upload = async (file, limit) => {
  form({ enctype: "multipart/form-data", entries: [["file", file]] }).submit();
  ask(limit);
  for (let tries = 0; !posted.length && tries < 200; tries += 1) await new Promise((done) => setTimeout(done, 5));
  return typeof posted[0] === "string" ? posted[0].slice("ardiaForm:form tok".length) : Buffer.from(posted[0]).toString("latin1");
};
(async () => {
  const file = new File([new Uint8Array([0, 255])], 'x".bin', { type: "image/png" });
  seen.withFile = await upload(file);
  seen.tooLarge = await upload(file, 100);
  context.Blob = class extends Blob { arrayBuffer() { return Promise.reject(new Error("changed")); } };
  seen.unreadable = await upload(file);
  console.log(JSON.stringify(seen));
})();
""".trimIndent()
}
