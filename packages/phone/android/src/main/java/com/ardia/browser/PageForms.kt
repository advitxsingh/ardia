package com.ardia.browser

class PostedForm(val body: ByteArray, val contentType: String, val origin: String, val page: String) {
    override fun equals(other: Any?): Boolean =
        other is PostedForm && contentType == other.contentType && origin == other.origin && page == other.page && body.contentEquals(other.body)

    override fun hashCode(): Int = body.contentHashCode()
}

internal class PageForms(private val later: (Long, Runnable) -> Unit) {
    private class Frame(val key: Any, val origin: String, val url: String, val send: (String) -> Unit)

    private class Ask(val frame: Frame, val page: String, val answer: (PostedForm?) -> Unit)

    private val posted = LinkedHashSet<String>()
    private val frames = LinkedHashMap<Any, Frame>()
    private val asks = LinkedHashMap<String, Ask>()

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
        val origin = PageMadeDownloads.webOrigin(sourceOrigin) ?: return true
        val parts = text.substring(PREFIX.length).split(' ', limit = 4)
        when (parts[0]) {
            "posts" -> parts.getOrNull(1)?.takeIf { parts.size == 2 && it.length <= MAX_URL_CHARS && BrowserUrl.isWeb(it) }?.let { url ->
                frames.remove(key)
                frames[key] = Frame(key, origin, url, send)
                if (frames.size > MOST_FRAMES) frames.remove(frames.keys.first())
            }
            "bye" -> frames.remove(key)
            "form" -> {
                val token = parts.getOrNull(1) ?: return true
                val ask = asks[token]?.takeIf { it.frame.key == key && it.frame.origin == origin } ?: return true
                asks.remove(token)
                val contentType = contentType(parts.getOrNull(2), token)
                val body = parts.getOrNull(3)?.takeIf { it.length <= MAX_BODY_CHARS }
                ask.answer(if (contentType == null || body == null) null else PostedForm(body.toByteArray(), contentType, origin, ask.page))
            }
        }
        return true
    }

    fun formFor(url: String, page: String?, answer: (PostedForm?) -> Unit) {
        val address = BrowserUrl.withoutFragment(url)
        val wasPosted = synchronized(posted) { posted.remove(address) }
        val frame = frames.values.lastOrNull { wasPosted && it.url == address } ?: return answer(null)
        val token = PageMadeDownloads.newToken()
        asks[token] = Ask(frame, page.orEmpty(), answer)
        frames.remove(frame.key)
        later(ANSWER_MILLIS, Runnable { asks.remove(token)?.answer?.invoke(null) })
        runCatching { frame.send("${PREFIX}ask $token $address") }
    }

    fun reset() {
        synchronized(posted) { posted.clear() }
        frames.clear()
        val waiting = asks.values.toList()
        asks.clear()
        waiting.forEach { it.answer(null) }
    }

    private fun contentType(kind: String?, token: String): String? = when (kind) {
        "application/x-www-form-urlencoded" -> kind
        "multipart/form-data" -> "$kind; boundary=$BOUNDARY$token"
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
        private const val SUBMITTER_KEPT_MILLIS = 1_000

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
  let submitted = null;
  let last = null;
  const encode = (form, token) => {
    const entries = [...form.data].map(([name, value]) => [lines(name), typeof value === "string" ? lines(value) : value]);
    const plain = entries.map(([name, value]) => [name, typeof value === "string" ? value : value.name]);
    if (!/^\s*utf/i.test(form.charset) && /[^\x00-\x7f]/.test(plain.join())) return null;
    if (form.type === "application/x-www-form-urlencoded") return new URLSearchParams(plain).toString();
    if (form.type !== "multipart/form-data" || entries.some(([, value]) => typeof value !== "string" && (value.size || value.name))) return null;
    const edge = "--$BOUNDARY" + token;
    const part = ([name, value]) => edge + "\r\nContent-Disposition: form-data; name=" + quoted(name) +
      (typeof value === "string" ? "\r\n\r\n" + value : '; filename=""\r\nContent-Type: application/octet-stream\r\n\r\n') + "\r\n";
    return entries.map(part).join("") + edge + "--\r\n";
  };
  addEventListener("submit", (event) => { if (event.isTrusted) submitted = event; }, true);
  addEventListener("formdata", (event) => {
    try {
      const form = event.target;
      if (submitted && event.timeStamp - submitted.timeStamp > $SUBMITTER_KEPT_MILLIS) submitted = null;
      const sent = submitted && submitted.eventPhase === 0 && submitted.target === form && !submitted.defaultPrevented;
      const by = sent ? submitted.submitter : null;
      if (((by && by.formMethod) || read(form, "method")) !== "post") {
        if (sent) last = null;
        return;
      }
      const url = (by && by.hasAttribute("formaction") ? by.formAction : read(form, "action")).split("#")[0];
      last = { url, type: (by && by.formEnctype) || read(form, "enctype"), charset: read(form, "acceptCharset") || document.characterSet, data: event.formData };
      say("posts " + url);
    } catch (error) {}
  }, true);
  bridge.addEventListener("message", (event) => {
    const data = typeof event.data === "string" ? event.data : "";
    if (!data.startsWith(prefix + "ask ")) return;
    const [, token, url] = data.split(" ");
    let answer = "";
    try {
      if (last && last.url === url) {
        const body = encode(last, token);
        if (body !== null && body.length <= $MAX_BODY_CHARS) answer = " " + last.type + " " + body;
        last = null;
      }
    } catch (error) {}
    say("form " + token + answer);
  });
  addEventListener("pagehide", () => { submitted = null; last = null; say("bye"); });
})();
""".trim()
    }
}
