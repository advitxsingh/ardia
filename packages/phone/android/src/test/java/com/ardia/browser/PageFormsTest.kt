package com.ardia.browser

import java.io.File
import java.util.concurrent.TimeUnit
import org.json.JSONObject
import org.junit.Assert.assertEquals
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
            assertEquals("", seen.getString("withFile"))
            assertEquals("", seen.getString("afterLeaving"))
            assertEquals("", seen.getString("askedTwice"))
            val edge = "------ArdiaFormtok"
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
const on = {};
const shown = {};
let clock = 1000;
class HTMLFormElement {}
for (const name of ["method", "action", "enctype", "acceptCharset"]) Object.defineProperty(HTMLFormElement.prototype, name, { get() { return shown.fields.get(this)[name]; } });
shown.fields = new WeakMap();
const context = {
  ardiaPage: { postMessage: (text) => posted.push(text), addEventListener: (type, listener) => heard.push(listener) },
  document: { characterSet: "UTF-8" },
  addEventListener: (type, listener) => { on[type] = listener; },
  HTMLFormElement, URLSearchParams,
};
context.window = context;
vm.createContext(context);
vm.runInContext(fs.readFileSync(process.argv[2], "utf8"), context);
const url = "https://a.example/export";
const form = (fields) => {
  const made = new HTMLFormElement();
  shown.fields.set(made, { method: "post", action: url + "#top", enctype: "application/x-www-form-urlencoded", acceptCharset: "", ...fields });
  return made;
};
const send = (target, entries, submitter, clicked) => {
  const data = new FormData();
  for (const [name, value] of entries) data.append(name, value);
  if (clicked) {
    const event = { isTrusted: true, target, submitter, defaultPrevented: false, eventPhase: 1, timeStamp: clock };
    on.submit(event);
    on.formdata({ target, formData: data, timeStamp: clock });
    event.eventPhase = 0;
  }
  on.formdata({ target, formData: data, timeStamp: clock });
  on.formdata({ target, formData: data, timeStamp: clock + 20 });
  clock += 2000;
};
const ask = () => {
  posted.length = 0;
  heard.forEach((listener) => listener({ data: "ardiaForm:ask tok " + url }));
  return posted[0].slice("ardiaForm:form tok".length).slice(1);
};
const button = (fields) => ({ formMethod: "", formEnctype: "", formAction: "https://a.example/page", hasAttribute: (name) => name in fields, ...fields });
const seen = {};
send(form({}), [["a", "1\n2"], ["caf\u00e9", "x & y"], ["go", "1"]], button({}), true);
seen.clicked = ask();
seen.askedTwice = ask();
send(form({}), [["a", "1"]]);
seen.scripted = ask();
const other = form({ method: "get", action: "https://a.example/other", enctype: "multipart/form-data" });
send(other, [["a", "1"]], button({ formaction: "", formAction: url, formMethod: "post", formEnctype: "application/x-www-form-urlencoded" }), true);
seen.overridden = ask();
send(form({ enctype: "text/plain" }), [["a", "1"]]);
seen.plainText = ask();
send(form({}), [["a", "1"]], button({ formMethod: "get" }), true);
seen.overriddenToGet = ask();
send(form({ method: "get" }), [["a", "1"]]);
seen.plainGet = ask();
const multipart = form({ enctype: "multipart/form-data" });
send(multipart, [["a\"\nb", "1\r2"], ["none", new File([], "")]]);
seen.multipart = ask();
send(multipart, [["file", new File(["x"], "x.txt")]]);
seen.withFile = ask();
send(form({}), [["a", "1"]]);
on.pagehide();
seen.afterLeaving = ask();
console.log(JSON.stringify(seen));
""".trimIndent()
}
