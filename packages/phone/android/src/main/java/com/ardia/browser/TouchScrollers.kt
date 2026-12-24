package com.ardia.browser

import java.util.WeakHashMap

object TouchScrollers {
    const val MESSAGE_PREFIX = "touchScroller:"
    const val KEEPS_PULL_PREFIX = "touchKeepsPull:"
    const val INNER_SCROLL_PREFIX = "innerScroll:"

    data class Report(val canScrollLeft: Boolean, val canScrollRight: Boolean, val atMillis: Long, val canScrollUp: Boolean = false, val keepsPull: Boolean? = null, val touch: String = "")

    data class InnerScroll(val scroller: String, val offset: Double, val atEnd: Boolean)

    private val reports = WeakHashMap<Any, Report>()
    private val scripted = WeakHashMap<Any, Boolean>()

    private fun isKey(text: String): Boolean = text.isNotEmpty() && text.length <= 32 && text.all { it.isLetterOrDigit() || it == '.' }

    fun parse(message: String?, atMillis: Long): Report? {
        val fields = message?.takeIf { it.startsWith(MESSAGE_PREFIX) }?.removePrefix(MESSAGE_PREFIX)?.split(':') ?: return null
        if (fields.size != 2 || !isKey(fields[1])) return null
        val (flags, touch) = fields
        if (flags.length != 4 || flags.take(3).any { it != '0' && it != '1' }) return null
        if (flags[3] != '1' && flags[3] != '-') return null
        return Report(flags[0] == '1', flags[1] == '1', atMillis, flags[2] == '1', if (flags[3] == '1') true else null, touch)
    }

    private fun answered(report: Report?, message: String): Report? {
        val fields = message.removePrefix(KEEPS_PULL_PREFIX).split(':')
        if (report == null || fields.size != 2 || !isKey(fields[1]) || fields[1] != report.touch) return null
        return when (fields[0]) {
            "1" -> report.copy(keepsPull = true)
            "0" -> report.copy(keepsPull = false)
            else -> null
        }
    }

    fun parseInnerScroll(message: String?): InnerScroll? {
        val fields = message?.takeIf { it.startsWith(INNER_SCROLL_PREFIX) }?.removePrefix(INNER_SCROLL_PREFIX)?.split(':') ?: return null
        if (fields.size != 3) return null
        val (scroller, offset, atEnd) = fields
        if (!isKey(scroller)) return null
        val pixels = offset.toIntOrNull()?.takeIf { it >= 0 } ?: return null
        if (atEnd != "0" && atEnd != "1") return null
        return InnerScroll(scroller, pixels.toDouble(), atEnd == "1")
    }

    fun report(view: Any, message: String?, atMillis: Long): Boolean {
        synchronized(reports) {
            val updated = if (message?.startsWith(KEEPS_PULL_PREFIX) == true) answered(reports[view], message) else parse(message, atMillis)
            reports[view] = updated ?: return false
        }
        return true
    }

    fun since(view: Any?, downMillis: Long): Report? {
        view ?: return null
        return synchronized(reports) { reports[view] }?.takeIf { it.atMillis >= downMillis }
    }

    fun installedOn(view: Any) {
        synchronized(scripted) { scripted[view] = true }
    }

    fun isInstalledOn(view: Any?): Boolean {
        view ?: return false
        return synchronized(scripted) { scripted.containsKey(view) }
    }

    val script: String = """
(() => {
  if (window.__ardiaTouchScroller || typeof ardiaPage === "undefined") return;
  window.__ardiaTouchScroller = true;
  const scrolls = (overflow) => /(auto|scroll|overlay)/.test(overflow);
  let watchShadowRoot = null;
  const parentAcrossShadow = (node) => {
    if (node.assignedSlot) return node.assignedSlot;
    if (node.parentElement) return node.parentElement;
    const rootNode = node.getRootNode();
    if (!rootNode || rootNode === document || !rootNode.host) return null;
    if (watchShadowRoot) watchShadowRoot(rootNode);
    return rootNode.host;
  };
  const pansUp = (touchAction) => /auto|manipulation|pan-y|pan-up/.test(touchAction);
  let unanswered = null;
  let answering = 0;
  let touches = 0;
  const forgetTouch = () => {
    if (unanswered) unanswered.target.removeEventListener("touchmove", answerOnFirstMove, true);
    unanswered = null;
  };
  const answerOnFirstMove = (move) => {
    if (!unanswered) return;
    const { down, touch } = unanswered;
    forgetTouch();
    answering = setTimeout(() => {
      const keeps = down.defaultPrevented || move.defaultPrevented;
      try { ardiaPage.postMessage("$KEEPS_PULL_PREFIX" + (keeps ? "1" : "0") + ":" + touch); } catch (error) {}
    }, 0);
  };
  window.addEventListener("touchmove", answerOnFirstMove, { capture: true, passive: true });
  window.addEventListener("touchstart", (event) => {
    clearTimeout(answering);
    forgetTouch();
    if (event.touches.length !== 1) return;
    let left = false;
    let right = false;
    let up = false;
    let keeps = false;
    let insideScroller = false;
    const bodyScrollsPage = getComputedStyle(document.documentElement).overflow === "visible";
    const root = document.scrollingElement;
    const touched = event.composedPath()[0] || event.target;
    const start = touched && touched.nodeType === 1 ? touched : touched && touched.parentElement;
    for (let node = start; node && node.nodeType === 1; node = parentAcrossShadow(node)) {
      const ofPage = node === document.documentElement || node === document.body;
      const room = ofPage ? 0 : node.scrollWidth - node.clientWidth;
      const sideways = room > 1 && !(left && right);
      const upward = !up && node !== root && node.scrollTop > 1;
      const style = getComputedStyle(node);
      const boxed = style.width !== "auto" && !node.ownerSVGElement && !/^table-(row|column)/.test(style.display);
      if (boxed && !insideScroller && !pansUp(style.touchAction)) keeps = true;
      if (boxed && style.overscrollBehaviorY !== "auto" && (ofPage || !/visible|clip/.test(style.overflowY))) keeps = true;
      if (boxed && scrolls(style.overflowY) && !(node === document.body && bodyScrollsPage)) insideScroller = true;
      if (upward && scrolls(style.overflowY)) up = true;
      if (sideways && scrolls(style.overflowX)) {
        const fromStart = Math.abs(node.scrollLeft);
        const rtl = style.direction === "rtl";
        const towardStart = fromStart > 1;
        const towardEnd = fromStart < room - 1;
        left = left || (rtl ? towardEnd : towardStart);
        right = right || (rtl ? towardStart : towardEnd);
      }
      if (left && right && up) break;
    }
    const touch = ++touches + "." + Math.random().toString(36).slice(2, 10);
    try { ardiaPage.postMessage("$MESSAGE_PREFIX" + (left ? "1" : "0") + (right ? "1" : "0") + (up ? "1" : "0") + (keeps ? "1" : "-") + ":" + touch); } catch (error) {}
    if (keeps || !start) return;
    unanswered = { down: event, target: start, touch };
    start.addEventListener("touchmove", answerOnFirstMove, { capture: true, passive: true });
  }, { capture: true, passive: true });
  if (window !== window.top) return;
  const documentKey = Math.random().toString(36).slice(2, 10);
  const scrollers = new WeakMap();
  let nextScroller = 1;
  let queued = null;
  let framing = false;
  const reportInnerScroll = () => {
    framing = false;
    const node = queued;
    queued = null;
    if (!node || !node.isConnected) return;
    const seen = scrollers.get(node);
    const top = Math.max(0, node.scrollTop);
    if (seen.top === top) return;
    seen.top = top;
    const atEnd = node.scrollHeight - node.clientHeight - top <= 2;
    const pixels = Math.round(top * (window.devicePixelRatio || 1));
    try { ardiaPage.postMessage("$INNER_SCROLL_PREFIX" + seen.key + ":" + pixels + ":" + (atEnd ? "1" : "0")); } catch (error) {}
  };
  const innerScrolled = (event) => {
    const node = event.target;
    if (!node || node.nodeType !== 1 || node === document.scrollingElement) return;
    if (node.clientHeight < window.innerHeight * 0.5 || node.clientWidth < window.innerWidth * 0.8) return;
    if (!scrollers.has(node)) scrollers.set(node, { key: documentKey + "." + nextScroller++, top: -1 });
    queued = node;
    if (framing) return;
    framing = true;
    requestAnimationFrame(reportInnerScroll);
  };
  document.addEventListener("scroll", innerScrolled, { capture: true, passive: true });
  const watchedShadowRoots = new WeakSet();
  watchShadowRoot = (shadowRoot) => {
    if (watchedShadowRoots.has(shadowRoot)) return;
    watchedShadowRoots.add(shadowRoot);
    shadowRoot.addEventListener("scroll", innerScrolled, { capture: true, passive: true });
  };
})();"""
}
