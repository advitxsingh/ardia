import ArdiaLibrary
import ArdiaShell
import Foundation
import Network
import Testing
import WebKit
@testable import ArdiaRuntime
@testable import ArdiaWeb

private final class IsolatingServer {
  let listener: NWListener
  var connections: [NWConnection] = []
  var isolates = false
  var holds: Set<String> = []
  var asked: [String] = []
  var held: [(NWConnection, Data)] = []

  init() async throws {
    listener = try NWListener(using: .tcp, on: .any)
    listener.newConnectionHandler = { [weak self] connection in
      MainActor.assumeIsolated { self?.answer(connection) }
    }
    let states = AsyncStream<NWListener.State> { continuation in
      listener.stateUpdateHandler = { continuation.yield($0) }
    }
    listener.start(queue: .main)
    for await state in states {
      if case .ready = state { return }
      if case .failed(let error) = state { throw error }
    }
  }

  func address(_ path: String) throws -> URL {
    let port = try #require(listener.port).rawValue
    return try #require(URL(string: "http://127.0.0.1:\(port)\(path)"))
  }

  func answer(_ connection: NWConnection) {
    connections.append(connection)
    connection.start(queue: .main)
    read(connection, after: Data())
  }

  func read(_ connection: NWConnection, after earlier: Data) {
    connection.receive(minimumIncompleteLength: 1, maximumLength: 8192) { data, _, isComplete, error in
      let head = earlier + (data ?? Data())
      let line = head.range(of: Data("\r\n".utf8)).map { String(decoding: head[..<$0.lowerBound], as: UTF8.self) }
      let mayGrow = !isComplete && error == nil && head.count < 65536
      MainActor.assumeIsolated {
        if let path = line?.split(separator: " ").dropFirst().first {
          self.reply(String(path), on: connection)
        } else if line == nil, mayGrow {
          self.read(connection, after: head)
        } else {
          connection.cancel()
        }
      }
    }
  }

  func reply(_ path: String, on connection: NWConnection) {
    asked.append(path)
    if isolates, path.hasPrefix("/moves") {
      let landing = path.replacing("/moves", with: "/isolated")
      return finish(connection, Data("HTTP/1.1 302 Found\r\nLocation: \(landing)\r\nCache-Control: no-store\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".utf8))
    }
    let policy = isolates && path.hasPrefix("/isolated") ? "Cross-Origin-Opener-Policy: same-origin\r\n" : ""
    let start = "<title>\(path)</title>" + String(repeating: "<p>\(path)</p>", count: 1000)
    let end = "<p>The end</p>"
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\(policy)Cache-Control: no-store\r\nContent-Length: \(start.utf8.count + end.utf8.count)\r\nConnection: close\r\n\r\n"
    if holds.contains(path) {
      connection.send(content: Data((head + start).utf8), completion: .contentProcessed { _ in })
      held.append((connection, Data(end.utf8)))
    } else {
      finish(connection, Data((head + start + end).utf8))
    }
  }

  func finish(_ connection: NWConnection, _ data: Data) {
    connection.send(content: data, completion: .contentProcessed { _ in connection.cancel() })
  }

  func release() {
    holds = []
    for (connection, rest) in held { finish(connection, rest) }
    held = []
  }

  func stop() {
    listener.cancel()
    for connection in connections { connection.cancel() }
  }
}

@Suite("Back in a restored tab to a page that now asks for a process of its own", .serialized, .timeLimit(.minutes(5)))
struct IsolatedBackTests {
  private struct Visit {
    let site: IsolatingServer
    let tab: WebTab
    let view: WKWebView
    let runtime: CoreRuntime
    let item: URL
    let landing: URL

    func shows(_ url: URL, loading: Bool) -> Bool {
      tab.state.url == url && tab.lastCommittedURL == url && tab.state.isLoading == loading
    }

    func stored() async -> [String] {
      await tab.lastNavigationCommit?.value
      return runtime.tabsSnapshot().tabs.filter { $0.id == tab.id }.map(\.url)
    }

    func visits(to url: URL) async throws -> Int {
      let all = try await LiveLibrarySource(runtime: runtime, downloadsDirectory: nil, actions: .none).history(query: "")
      return all.count { $0.url == url.absoluteString }
    }
  }

  static func until(_ what: String, sourceLocation: SourceLocation = #_sourceLocation, _ isTrue: () -> Bool) async throws {
    let deadline = Date.now.addingTimeInterval(30)
    while Date.now < deadline {
      if isTrue() { return }
      try await Task.sleep(for: .milliseconds(5))
    }
    try #require(isTrue(), "timed out waiting for \(what)", sourceLocation: sourceLocation)
  }

  static func remains(_ what: String, sourceLocation: SourceLocation = #_sourceLocation, _ isTrue: () -> Bool) async throws {
    for _ in 0..<60 {
      try #require(isTrue(), "\(what)", sourceLocation: sourceLocation)
      try await Task.sleep(for: .milliseconds(5))
    }
  }

  private static func back(to path: String, after earlier: [String] = [], holding: Bool = false, _ steps: (Visit) async throws -> Void) async throws {
    let site = try await IsolatingServer()
    defer { site.stop() }
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let model = AppModel(core: runtime)
    let session = ClearOnLeavingTests.session(in: scratch.root.appending(path: "web"))
    session.attach(model)
    let item = try site.address(path), home = try site.address("/home")
    let landingPath = path.replacing("/moves", with: "/isolated")
    let opened = try runtime.apply(.open(url: "https://start.example/", isPrivate: false, fromAnotherApp: false), nowMs: 1)
    let id = try #require(opened.selectedId)

    let first = WebTab(id: id, isPrivate: false, url: nil, title: "", session: session)
    first.makeLive()
    for page in try earlier.map({ try site.address($0) }) + [item, home] {
      first.load(page)
      try await until("\(page) to open") { first.lastCommittedURL == page && !first.state.isLoading }
    }
    try #require(first.saveState() != nil)
    await first.lastNavigationCommit?.value
    first.discard()
    await session.sessions.flushed()

    let tab = WebTab(id: id, isPrivate: false, url: home, title: "", session: session)
    tab.makeLive()
    defer { withExtendedLifetime((model, session)) { tab.discard() } }
    try await until("the restored page") { tab.lastCommittedURL == home && !tab.state.isLoading }
    let view = try #require(tab.webView)
    site.isolates = true
    site.asked = []
    if holding { site.holds = [landingPath] }
    tab.goBack()
    try await until("the isolated page") { tab.state.title == landingPath }
    try await steps(Visit(site: site, tab: tab, view: view, runtime: runtime, item: item, landing: try site.address(landingPath)))
    #expect(site.asked.count { $0 == landingPath } == 1)
    await runtime.close()
  }

  @Test("It stops loading at the address it arrived at, after one request", arguments: [("/moves", false), ("/isolated", false), ("/moves", true)])
  func ends(path: String, arrivesSlowly: Bool) async throws {
    try await Self.back(to: path, holding: arrivesSlowly) { visit in
      if arrivesSlowly {
        try await Self.remains("the page is still arriving") { visit.shows(visit.landing, loading: true) }
        visit.site.release()
      }
      try await Self.until("the load to end") { visit.shows(visit.landing, loading: false) }
      try await Self.remains("the load has ended") { visit.shows(visit.landing, loading: false) }
      #expect(visit.site.asked == (path == "/moves" ? ["/moves", "/isolated"] : ["/isolated"]))
      #expect(visit.tab.state.canGoForward)
      #expect(await visit.stored() == [visit.landing.absoluteString])
      #expect(try await visit.visits(to: visit.landing) > 0)
      if path == "/moves" { #expect(try await visit.visits(to: visit.item) == 1) }
    }
  }

  @Test("An older visit to the address it was asked at isn't taken for the page on screen")
  func repeats() async throws {
    try await Self.back(to: "/moves", after: ["/moves", "/between"]) { visit in
      try await Self.until("the load to end") { visit.shows(visit.landing, loading: false) }
      try await Self.remains("the page keeps its address") { visit.shows(visit.landing, loading: false) }
      #expect(await visit.stored() == [visit.landing.absoluteString])
      #expect(try await visit.visits(to: visit.item) == 2)
    }
  }

  @Test("Stop ends it while it is still arriving")
  func stops() async throws {
    try await Self.back(to: "/moves", holding: true) { visit in
      try await Self.remains("the page is still arriving") { visit.shows(visit.landing, loading: true) }
      visit.tab.stopLoading()
      try await Self.until("the load to end") { visit.shows(visit.landing, loading: false) }
      try await Self.remains("the load has ended") { visit.shows(visit.landing, loading: false) }
      #expect(visit.tab.state.failure == nil)
    }
  }

  @Test("The page can change its address, even to the one it was asked at", arguments: ["/pushed", "/moves"])
  func pushes(path: String) async throws {
    try await Self.back(to: "/moves") { visit in
      try await Self.until("the load to end") { visit.shows(visit.landing, loading: false) }
      let pushed = try visit.site.address(path)
      _ = try await visit.view.evaluateJavaScript("history.pushState(null, '', '\(path)'); 1")
      try await Self.until("the new address") { visit.shows(pushed, loading: false) }
      #expect(await visit.stored() == [pushed.absoluteString])
    }
  }

  @Test("The next load shows as loading and ends", arguments: ["/next", "/moves"], [false, true])
  func loadsNext(path: String, whileArriving: Bool) async throws {
    try await Self.back(to: "/moves", holding: whileArriving) { visit in
      try await Self.until("the isolated page's address") { visit.shows(visit.landing, loading: whileArriving) }
      let next = try visit.site.address(path)
      visit.site.isolates = false
      visit.site.holds = [path]
      visit.tab.load(next)
      if whileArriving {
        try await Self.until("the next page") {
          #expect(visit.tab.state.isLoading)
          return visit.tab.state.title == path
        }
      } else {
        try await Self.until("the next page") { visit.tab.state.title == path }
      }
      try await Self.remains("the next page is still arriving") { visit.shows(next, loading: true) }
      visit.site.release()
      try await Self.until("the next load to end") { visit.shows(next, loading: false) }
      #expect(await visit.stored() == [next.absoluteString])
    }
  }
}
