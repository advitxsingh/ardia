package com.ardia.browser

import java.util.UUID

class PostedForm(val body: ByteArray, val contentType: String, val origin: String, val page: String) {
    override fun equals(other: Any?): Boolean =
        other is PostedForm && contentType == other.contentType && origin == other.origin && page == other.page && body.contentEquals(other.body)

    override fun hashCode(): Int = body.contentHashCode()
}

internal class PageForms(private val later: (Long, Runnable) -> Unit) {
    private class Frame(val key: Any, val origin: String?, val number: Int, val url: String, val send: (String) -> Unit)

    private class Ask(val frame: Frame, val page: String, val boundary: String, val answer: (PostedForm?) -> Unit)

    private val posted = LinkedHashSet<String>()
    private val frames = LinkedHashMap<Any, Frame>()
    private val asks = LinkedHashMap<String, Ask>()
    private val boundarySecret = PageMadeDownloads.newToken()

    fun requested(url: String, method: String?) {
        val address = BrowserUrl.withoutFragment(url)
        synchronized(posted) {
            posted.remove(address)
            if (!method.equals("POST", ignoreCase = true) || address.length > MAX_URL_CHARS) return
            posted.add(address)
            if (posted.size > MOST_POSTED) posted.remove(posted.first())
        }
    }

    fun heard(text: String?, sourceOrigin: String, key: Any, send: (String) -> Unit): Boolean {
        if (text == null || !text.startsWith(PREFIX)) return false
        if (text.length > MAX_MESSAGE_CHARS) return true
        val origin = PageMadeDownloads.webOrigin(sourceOrigin)
        val parts = text.substring(PREFIX.length).split(' ', limit = 4)
        when (parts[0]) {
            "posts" -> parts.getOrNull(2)?.takeIf { parts.size == 3 && it.length <= MAX_URL_CHARS && BrowserUrl.isWeb(it) }?.let { url ->
                frames.remove(key)
                frames[key] = Frame(key, origin, parts[1].toIntOrNull() ?: return true, url, send)
                if (frames.size > MOST_FRAMES) frames.remove(frames.keys.first())
            }
            "bye" -> frames.remove(key)
            "form" -> {
                val token = parts.getOrNull(1)
                if (token == null || origin == null) return true
                val ask = asks[token]?.takeIf { it.frame.key == key && it.frame.origin == origin } ?: return true
                asks.remove(token)
                val contentType = contentType(parts.getOrNull(2), ask.boundary)
                val body = parts.getOrNull(3)?.takeIf { it.length <= MAX_BODY_CHARS }
                ask.answer(if (contentType == null || body == null) null else PostedForm(body.toByteArray(), contentType, origin, ask.page))
            }
        }
        return true
    }

    fun wasPosted(url: String): Boolean = synchronized(posted) { BrowserUrl.withoutFragment(url) in posted }

    fun formFor(url: String, page: String?, answer: (PostedForm?) -> Unit) {
        val address = BrowserUrl.withoutFragment(url)
        val wasPosted = synchronized(posted) { posted.remove(address) }
        val frame = frames.values.singleOrNull { it.url == address }
        if (!wasPosted || frame?.origin == null) return answer(null)
        val token = PageMadeDownloads.newToken()
        val boundary = BOUNDARY + UUID.nameUUIDFromBytes("$boundarySecret ${frame.origin} $address".toByteArray())
        asks[token] = Ask(frame, page.orEmpty(), boundary, answer)
        frames.remove(frame.key)
        later(ANSWER_MILLIS, Runnable { asks.remove(token)?.answer?.invoke(null) })
        runCatching { frame.send("${PREFIX}ask $token ${frame.number} $boundary") }
    }

    fun reset() {
        synchronized(posted) { posted.clear() }
        frames.clear()
        val waiting = asks.values.toList()
        asks.clear()
        waiting.forEach { it.answer(null) }
    }

    private fun contentType(kind: String?, boundary: String): String? = when (kind) {
        "application/x-www-form-urlencoded" -> kind
        "multipart/form-data" -> "$kind; boundary=$boundary"
        else -> null
    }

    companion object {
        const val PREFIX = "ardiaForm:"
        const val ANSWER_MILLIS = 1_000L
        const val MAX_URL_CHARS = 8 * 1024
        const val MAX_BODY_CHARS = 512 * 1024
        const val MOST_POSTED = 64
        const val MOST_FRAMES = 32
        private const val MAX_MESSAGE_CHARS = MAX_BODY_CHARS + 128
        private const val BOUNDARY = "----ArdiaForm"

        val script: String = """
(() => {
  if (window.__ardiaForms || typeof ardiaPage === "undefined") return;
  Object.defineProperty(window, "__ardiaForms", { value: true });
  const bridge = ardiaPage;
  const prefix = "$PREFIX";
  const read = (form, name) => Object.getOwnPropertyDescriptor(HTMLFormElement.prototype, name).get.call(form);
  const say = (text) => { try { bridge.postMessage(prefix + text); } catch (error) {} };
  const lines = (text) => text.replace(/\r\n|\r|\n/g, "\r\n");
  const quoted = (name) => '"' + name.replace(/\r/g, "%0D").replace(/\n/g, "%0A").replace(/"/g, "%22") + '"';
  const address = (url) => url.split("#")[0];
  const submitted = new WeakMap();
  const doubts = [];
  let last = null;
  let number = 0;
  const copy = (data) => {
    let left = $MAX_BODY_CHARS;
    for (const [name, value] of data) if ((left -= name.length + (value.length ?? value.name.length) + 1) < 0) return null;
    return [...data].map(([name, value]) => typeof value === "string" ? [name, value] : [name, value.name, value.size]);
  };
  const same = (one, other) => JSON.stringify(one) === JSON.stringify(other);
  const settle = () => {
    if (last && last.data) {
      const entries = copy(last.data);
      if (same(entries, last.seen)) last.entries = entries;
      last.data = null;
    }
    for (const { post, data } of doubts.splice(0)) if (data && !same(copy(data), post.entries)) post.unsure = true;
  };
  const doubt = (form, url, data) => {
    if (form !== last.form && address(url) !== last.url) return;
    doubts.push({ post: last, form, data: address(url) === last.url && data });
    setTimeout(settle, 0);
  };
  const encode = (post, boundary) => {
    const plain = post.entries.map(([name, value]) => [lines(name), lines(value)]);
    if (!/^\s*utf/i.test(post.charset) && /[^\x00-\x7f]/.test(plain.join())) return null;
    if (post.type === "application/x-www-form-urlencoded") return new URLSearchParams(plain).toString();
    const uploads = post.entries.some(([, value, size]) => size !== undefined && (value || size));
    if (post.type !== "multipart/form-data" || uploads || plain.join().includes(boundary)) return null;
    const part = ([name, value], at) => "--" + boundary + "\r\nContent-Disposition: form-data; name=" + quoted(name) +
      (post.entries[at].length < 3 ? "\r\n\r\n" + value : '; filename=""\r\nContent-Type: application/octet-stream\r\n\r\n') + "\r\n";
    return plain.map(part).join("") + "--" + boundary + "--\r\n";
  };
  const afterOthers = (type, event, run, done) => {
    const late = (heard) => { if (heard === event) run(); };
    addEventListener(type, late);
    setTimeout(() => { removeEventListener(type, late); done(); }, 0);
  };
  addEventListener("submit", (event) => {
    if (!event.isTrusted) return;
    const form = event.target;
    submitted.set(form, event);
    afterOthers("submit", event, () => { if (!form.isConnected) submitted.delete(form); }, () => submitted.delete(form));
  }, true);
  addEventListener("formdata", (event) => {
    if (!event.isTrusted) return;
    try {
      const form = event.target;
      const submit = submitted.get(form);
      if (!submit || submit.eventPhase !== 0 || submit.defaultPrevented || !form.isConnected) {
        if (last && read(form, "method") === "post") doubt(form, read(form, "action"), event.formData);
        return;
      }
      submitted.delete(form);
      settle();
      const before = last;
      last = null;
      const by = submit.submitter;
      if (((by && by.formMethod) || read(form, "method")) !== "post") return;
      const post = { form, event, data: event.formData, number: ++number };
      post.url = address(by && by.hasAttribute("formaction") ? by.formAction : read(form, "action"));
      post.type = (by && by.formEnctype) || read(form, "enctype");
      post.target = by && by.hasAttribute("formtarget") ? by.formTarget : read(form, "target");
      post.charset = read(form, "acceptCharset") || document.characterSet;
      post.unsure = Boolean(before && before.url === post.url && (before.unsure || before.target !== post.target || before.event.eventPhase !== 0));
      last = post;
      afterOthers("formdata", event, () => { post.seen = copy(event.formData); }, settle);
      say("posts " + number + " " + post.url);
    } catch (error) {}
  }, true);
  if (window.navigation) navigation.addEventListener("navigate", (event) => {
    if (!last || !event.formData) return;
    const rebuilt = doubts.map((one) => one.form).lastIndexOf(last.form);
    if (rebuilt >= 0) doubts.splice(rebuilt, 1);
    else doubt(null, event.destination.url, event.formData);
  });
  bridge.addEventListener("message", (event) => {
    const data = typeof event.data === "string" ? event.data : "";
    if (!data.startsWith(prefix + "ask ")) return;
    const [, token, asked, boundary] = data.split(" ");
    let answer = "";
    try {
      settle();
      if (last && String(last.number) === asked) {
        const post = last;
        last = null;
        const body = post.entries && !post.unsure ? encode(post, boundary) : null;
        if (body !== null && body.length <= $MAX_BODY_CHARS) answer = " " + post.type + " " + body;
      }
    } catch (error) {}
    say("form " + token + answer);
  });
  addEventListener("pagehide", () => { last = null; say("bye"); });
})();
""".trim()
    }
}
