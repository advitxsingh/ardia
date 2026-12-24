package com.ardia.browser

import java.util.UUID

class PostedForm(val body: ByteArray, val contentType: String, val origin: String, val page: String) {
    override fun equals(other: Any?): Boolean =
        other is PostedForm && contentType == other.contentType && origin == other.origin && page == other.page && body.contentEquals(other.body)

    override fun hashCode(): Int = body.contentHashCode()
}

internal class PageForms(private val takesBytes: () -> Boolean = { true }, private val opener: () -> PageForms? = { null }, private val later: (Long, Runnable) -> Unit) {
    private class Frame(val key: Any, val origin: String?, val url: String, val hasFiles: Boolean, val send: (String) -> Unit) {
        var claimant: PageForms? = null
        var isContested = false
    }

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
        claim(address, this)
        opener()?.claim(address, this)
    }

    private fun claim(address: String, page: PageForms) = synchronized(frames) {
        for (frame in frames.values.filter { it.url == address }) {
            frame.isContested = frame.isContested || (frame.claimant != null && (frame.claimant !== page || page !== this))
            frame.claimant = page
        }
    }

    fun heard(text: String?, sourceOrigin: String, key: Any, send: (String) -> Unit): Boolean {
        if (text == null || !text.startsWith(PREFIX)) return false
        if (text.length > MAX_MESSAGE_CHARS) return true
        val origin = PageMadeDownloads.webOrigin(sourceOrigin)
        val parts = text.substring(PREFIX.length).split(' ', limit = 4)
        when (parts[0]) {
            "posts" -> parts.getOrNull(1)?.takeIf { it.length <= MAX_URL_CHARS && BrowserUrl.isWeb(it) }?.let { url ->
                val hasFiles = parts.size == 3 && parts[2] == "files"
                if (parts.size != 2 && !hasFiles) return true
                synchronized(frames) {
                    frames.remove(key)
                    frames[key] = Frame(key, origin, url, hasFiles, send)
                    if (frames.size > MOST_FRAMES) frames.remove(frames.keys.first())
                }
            }
            "bye" -> synchronized(frames) { frames.remove(key) }
            "form" -> answered(parts.getOrNull(1), parts.getOrNull(2), origin, key) {
                parts.getOrNull(3)?.takeIf { it.length <= MAX_BODY_CHARS }?.toByteArray()
            }
        }
        return true
    }

    fun heardBytes(message: ByteArray, sourceOrigin: String, key: Any) {
        if (message.size !in BYTES_HEAD..BYTES_HEAD + MAX_FILES_BODY_BYTES) return
        val head = String(message, 0, BYTES_HEAD, Charsets.US_ASCII).split(' ')
        if (head.size != 3 || head[0] != "${PREFIX}form") return
        answered(head[1], "multipart/form-data", PageMadeDownloads.webOrigin(sourceOrigin), key) { message.copyOfRange(BYTES_HEAD, message.size) }
    }

    private fun answered(token: String?, kind: String?, origin: String?, key: Any, body: () -> ByteArray?) {
        if (token == null || origin == null) return
        val ask = asks[token]?.takeIf { it.frame.key == key && it.frame.origin == origin } ?: return
        asks.remove(token)
        val contentType = contentType(kind, ask.boundary)
        val bytes = if (contentType == null) null else body()
        ask.answer(if (contentType == null || bytes == null) null else PostedForm(bytes, contentType, origin, ask.page))
    }

    fun formFor(url: String, page: String?, openerPage: String? = null, live: List<PageForms> = emptyList(), answer: (PostedForm?) -> Unit) {
        val address = BrowserUrl.withoutFragment(url)
        val wasPosted = synchronized(posted) { posted.remove(address) }
        val named = (live + this).distinct().flatMap { forms -> forms.framesNaming(address).map { forms to it } }
        val (holder, frame) = named.singleOrNull() ?: return answer(null)
        if (!wasPosted || (frame.claimant ?: holder) !== this || frame.isContested || frame.origin == null) return answer(null)
        holder.ask(frame, if (holder === this) page else openerPage, address, answer)
    }

    private fun framesNaming(address: String): List<Frame> = synchronized(frames) { frames.values.filter { it.url == address } }

    private fun ask(frame: Frame, page: String?, address: String, answer: (PostedForm?) -> Unit) {
        val token = PageMadeDownloads.newToken()
        val boundary = BOUNDARY + UUID.nameUUIDFromBytes("$boundarySecret ${frame.origin} $address".toByteArray())
        asks[token] = Ask(frame, page.orEmpty(), boundary, answer)
        synchronized(frames) { frames.remove(frame.key) }
        later(if (frame.hasFiles) FILES_ANSWER_MILLIS else ANSWER_MILLIS, Runnable { asks.remove(token)?.answer?.invoke(null) })
        runCatching { frame.send("${PREFIX}ask $token $address $boundary ${if (takesBytes()) MAX_FILES_BODY_BYTES else 0}") }
    }

    fun reset() {
        synchronized(posted) { posted.clear() }
        synchronized(frames) { frames.clear() }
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
        const val FILES_ANSWER_MILLIS = 10_000L
        const val MAX_URL_CHARS = 8 * 1024
        const val MAX_BODY_CHARS = 512 * 1024
        const val MAX_FILES_BODY_BYTES = 8 * 1024 * 1024
        const val MOST_POSTED = 64
        const val MOST_FRAMES = 32
        private const val MAX_MESSAGE_CHARS = MAX_BODY_CHARS + 128
        private const val BYTES_HEAD = PREFIX.length + 38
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
  const nativeSubmit = HTMLFormElement.prototype.submit;
  const rootOf = HTMLFormElement.prototype.getRootNode;
  const apply = Reflect.apply;
  const watched = new WeakSet();
  const submitted = new WeakMap();
  let submitting = null;
  let last = null;
  const copy = (data) => [...data].map(([name, value]) => typeof value === "string" ? [name, value] : [name, value.webkitRelativePath || value.name, value]);
  const holdsFile = ([, name, file]) => file && (name || file.size);
  const same = (some, others) => some.length === others.length && some.every((entry, at) => entry.length === others[at].length && entry.every((part, index) => part === others[at][index]));
  const settle = (post, exact) => {
    if (!post.data) return;
    try {
      const entries = copy(post.data);
      if (exact || same(entries, post.seen)) post.entries = entries;
    } catch (error) {}
    post.data = null;
  };
  const encode = (post, boundary) => {
    const plain = post.entries.map(([name, value]) => [name, value]).join();
    if (!/^\s*utf/i.test(post.charset) && /[^\x00-\x7f]/.test(plain)) return null;
    if (post.type === "application/x-www-form-urlencoded") return new URLSearchParams(post.entries.map(([name, value]) => [lines(name), lines(value)])).toString();
    if (post.type !== "multipart/form-data" || plain.includes(boundary)) return null;
    const parts = post.entries.flatMap(([name, value, file]) => [
      "--" + boundary + "\r\nContent-Disposition: form-data; name=" + quoted(lines(name)) +
        (file ? "; filename=" + quoted(value) + "\r\nContent-Type: " + (file.type || "application/octet-stream") : "") + "\r\n\r\n",
      file ? (value || file.size ? file : "") : lines(value),
      "\r\n",
    ]).concat("--" + boundary + "--\r\n");
    return post.entries.some(holdsFile) ? new Blob(parts) : parts.join("");
  };
  HTMLFormElement.prototype.submit = ({
    submit() {
      const outer = submitting;
      const own = { form: this, post: null };
      submitting = own;
      try {
        try { watch(apply(rootOf, this, [])); } catch (error) {}
        return apply(nativeSubmit, this, arguments);
      } finally {
        submitting = outer;
        if (own.post) settle(own.post, true);
        else last = null;
      }
    },
  }).submit;
  const onSubmit = (event) => {
    if (!event.isTrusted) return;
    const form = event.target;
    submitted.set(form, event);
    setTimeout(() => { if (submitted.get(form) === event) submitted.delete(form); }, 0);
  };
  const onFormData = (event) => {
    if (!event.isTrusted) return;
    try {
      const form = event.target;
      const byScript = submitting && submitting.form === form && !submitting.post;
      const submit = byScript ? null : submitted.get(form);
      if (!byScript && !(submit && submit.eventPhase === 0 && !submit.defaultPrevented)) return;
      const post = { data: event.formData };
      if (byScript) submitting.post = post;
      else submitted.delete(form);
      const before = last;
      last = null;
      const by = submit && submit.submitter;
      if (((by && by.formMethod) || read(form, "method")) !== "post") return;
      post.url = (by && by.hasAttribute("formaction") ? by.formAction : read(form, "action")).split("#")[0];
      post.type = (by && by.formEnctype) || read(form, "enctype");
      post.target = by && by.hasAttribute("formtarget") ? by.formTarget : read(form, "target");
      post.charset = read(form, "acceptCharset") || document.characterSet;
      post.unsure = Boolean(before && before.url === post.url && (before.unsure || before.target !== post.target));
      last = post;
      event.currentTarget.addEventListener("formdata", (later) => { if (later === event) post.seen = copy(post.data); }, { once: true });
      setTimeout(() => settle(post), 0);
      say("posts " + post.url + (copy(post.data).some(holdsFile) ? " files" : ""));
    } catch (error) {}
  };
  const listen = (root) => {
    root.addEventListener("submit", onSubmit, true);
    root.addEventListener("formdata", onFormData, true);
  };
  const watch = (root) => {
    if (!(root instanceof ShadowRoot) || watched.has(root)) return;
    watched.add(root);
    listen(root);
  };
  listen(window);
  for (const type of ["click", "keydown"]) addEventListener(type, (event) => { if (event.isTrusted) event.composedPath().forEach(watch); }, true);
  bridge.addEventListener("message", (event) => {
    const data = typeof event.data === "string" ? event.data : "";
    if (!data.startsWith(prefix + "ask ")) return;
    const [, token, url, boundary, limit] = data.split(" ");
    const head = "form " + token;
    let answer = "";
    try {
      if (last && last.url === url) {
        const post = last;
        last = null;
        settle(post);
        const body = post.entries && !post.unsure ? encode(post, boundary) : null;
        if (body instanceof Blob) {
          if (body.size <= Number(limit)) {
            new Blob([prefix + head + " ", body]).arrayBuffer().then((bytes) => bridge.postMessage(bytes)).catch(() => say(head));
            return;
          }
        } else if (body !== null && body.length <= $MAX_BODY_CHARS) answer = " " + post.type + " " + body;
      }
    } catch (error) {}
    say(head + answer);
  });
  addEventListener("pagehide", () => { last = null; say("bye"); });
})();
""".trim()
    }
}
