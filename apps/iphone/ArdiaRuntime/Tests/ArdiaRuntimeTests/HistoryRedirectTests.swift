import Foundation
import Network
import Synchronization
import Testing
import WebKit
@testable import ArdiaWeb

@Suite("Back or Forward in a restored tab, to a page that now redirects to another site", .serialized, .timeLimit(.minutes(2)))
struct HistoryRedirectTests {
  enum Step: CaseIterable { case back, forward }

  static func until(_ what: String, _ isTrue: () -> Bool) async throws {
    let deadline = Date.now.addingTimeInterval(10)
    while Date.now < deadline {
      if isTrue() { return }
      try await Task.sleep(for: .milliseconds(2))
    }
    try #require(isTrue(), "timed out waiting for \(what)")
  }

  static func open(_ url: URL, in tab: WebTab) async throws {
    tab.load(url)
    try await until("\(url) to open") { tab.lastCommittedURL == url && !tab.state.isLoading }
  }

  static func restored(_ site: MovedSite, _ steps: (WebTab) async throws -> Void) async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let session = ClearOnLeavingTests.session(in: scratch.root)
    let first = WebTab(id: "moved", isPrivate: false, url: nil, title: "", session: session)
    first.makeLive()
    for path in ["/item", "/home", "/item2"] { try await open(site.page(path), in: first) }
    first.goBack()
    try await until("the middle page") { first.lastCommittedURL == site.page("/home") && !first.state.isLoading }
    try #require(first.saveState() != nil)
    first.discard()
    await session.sessions.flushed()

    let tab = WebTab(id: "moved", isPrivate: false, url: site.page("/home"), title: "", session: session)
    tab.makeLive()
    defer { withExtendedLifetime(session) { tab.discard() } }
    try await until("the restored page") { tab.lastCommittedURL == site.page("/home") && !tab.state.isLoading }
    try #require(tab.state.canGoBack && tab.state.canGoForward)
    site.move()
    try await steps(tab)
  }

  @Test("The page it redirects to opens", arguments: Step.allCases)
  func arrives(_ step: Step) async throws {
    let site = try await MovedSite()
    try await Self.restored(site) { tab in
      step == .back ? tab.goBack() : tab.goForward()
      try await Self.until("the redirect") { tab.state.url == site.other }
      site.release()
      try await Self.until("the other site") { tab.lastCommittedURL == site.other && !tab.state.isLoading }
      #expect(tab.state.url == site.other)
      #expect(tab.state.title == "/other")
      #expect(site.asked("/other") == 1)
    }
  }

  @Test("Stop ends the load, and the next one shows as loading and opens", arguments: [0, 20, 100, 400])
  func stops(milliseconds: Int) async throws {
    let site = try await MovedSite()
    try await Self.restored(site) { tab in
      tab.goBack()
      try await Self.until("the redirect") { tab.state.url == site.other }
      try await Task.sleep(for: .milliseconds(milliseconds))
      tab.stopLoading()
      try await Self.until("the load to end") { !tab.state.isLoading && tab.state.url == site.page("/home") }
      tab.load(site.page("/held"))
      try await Self.until("the next load to show") { tab.state.isLoading && site.asked("/held") == 1 }
      site.release()
      try await Self.until("the next page") { tab.lastCommittedURL == site.page("/held") && !tab.state.isLoading }
    }
  }
}

nonisolated final class MovedSite: Sendable {
  private struct Traffic {
    var hasMoved = false
    var isReleased = false
    var asked: [String] = []
    var held: [(NWConnection, String)] = []
  }

  private let queue = DispatchQueue(label: "moved-site")
  private let listener: NWListener
  private let traffic = Mutex(Traffic())
  private let port: UInt16

  init() async throws {
    let parameters = NWParameters.tcp
    parameters.requiredLocalEndpoint = .hostPort(host: .ipv4(.loopback), port: .any)
    let listener = try NWListener(using: parameters)
    self.listener = listener
    let (states, reports) = AsyncStream.makeStream(of: NWListener.State.self)
    listener.stateUpdateHandler = { reports.yield($0) }
    let (connections, arrivals) = AsyncStream.makeStream(of: NWConnection.self)
    listener.newConnectionHandler = { arrivals.yield($0) }
    listener.start(queue: queue)
    for await state in states {
      if case .failed(let error) = state { throw error }
      if case .ready = state { break }
    }
    port = try #require(listener.port).rawValue
    Task { [weak self] in
      for await connection in connections { self?.accept(connection) }
    }
  }

  deinit { listener.cancel() }

  var other: URL { URL(string: "http://localhost:\(port)/other")! }

  func page(_ path: String) -> URL { URL(string: "http://127.0.0.1:\(port)\(path)")! }

  func move() { traffic.withLock { $0.hasMoved = true } }

  func asked(_ path: String) -> Int { traffic.withLock { $0.asked.count { $0 == path } } }

  func release() {
    let held = traffic.withLock { traffic in
      traffic.isReleased = true
      defer { traffic.held = [] }
      return traffic.held
    }
    for (connection, path) in held { show(path, on: connection) }
  }

  private func accept(_ connection: NWConnection) {
    connection.start(queue: queue)
    connection.receive(minimumIncompleteLength: 1, maximumLength: 65536) { [weak self] data, _, _, _ in
      let words = String(decoding: data ?? Data(), as: UTF8.self).split(separator: " ")
      guard let self, words.count > 1 else { return connection.cancel() }
      self.answer(String(words[1]), on: connection)
    }
  }

  private func answer(_ path: String, on connection: NWConnection) {
    let (moved, waits) = traffic.withLock { traffic in
      traffic.asked.append(path)
      let waits = ["/other", "/held"].contains(path) && !traffic.isReleased
      if waits { traffic.held.append((connection, path)) }
      return (traffic.hasMoved && path.hasPrefix("/item"), waits)
    }
    if moved {
      send("302 Found", "Location: \(other)", "", on: connection)
    } else if !waits {
      show(path, on: connection)
    }
  }

  private func show(_ path: String, on connection: NWConnection) {
    send("200 OK", "Content-Type: text/html", "<title>\(path)</title>\(path)", on: connection)
  }

  private func send(_ status: String, _ header: String, _ body: String, on connection: NWConnection) {
    let head = "HTTP/1.1 \(status)\r\n\(header)\r\nCache-Control: no-store\r\nContent-Length: \(body.utf8.count)\r\nConnection: close\r\n\r\n"
    connection.send(content: Data((head + body).utf8), completion: .contentProcessed { _ in connection.cancel() })
  }
}
