import XCTest

final class WorkFeedTests: XCTestCase {
    private func snapshot() throws -> WorkFeed {
        let json = #"{"machine":"owner","sources":["Compi"],"unavailable":[],"items":[{"id":"pane-a","revision":"r1","title":"Layout","detail":"Which layout?","harness":"OMP","source":"Compi","state":"waiting","updated_ms":123,"workers":[{"name":"Tests","state":"finished"}],"action":"answer","choices":["Previous","New"]},{"id":"pane-b","revision":"r1","title":"Layout","detail":"Idle","harness":"OMP","source":"Compi","state":"idle","updated_ms":0,"workers":[],"action":"follow_up","choices":[]}] }"#
        return try JSONDecoder().decode(WorkFeed.self, from: Data(json.utf8))
    }

    func testAgentAnswerRequiresAnAuthorizedCurrentAgentTurnNotHistoryOrAPane() {
        let pairing = UUID()
        let ref = WorkRef(machine: "Mac", id: "task", revision: "one", pairingID: pairing)
        func source(_ state: String = "finished", owner: UUID? = nil, revision: String = "one",
                    source: String = "Compi", harness: String = "OMP", allowed: Bool? = true,
                    unavailable: [String] = [], historyOnly: Bool = false, updated: UInt64 = 1) -> String? {
            let item = WorkItem(id: ref.id, revision: revision, title: "Same title", source: source, harness: harness,
                                model: nil, project: nil, state: state, detail: "", updated_ms: updated, workers: [], choices: [])
            let feed = WorkFeed(machine: ref.machine, items: historyOnly ? [] : [item], sources: [source],
                                unavailable: unavailable, history: [item], pairingID: owner ?? pairing)
            return AgentAnswer.source(for: ref, in: feed, allowed: allowed)
        }
        XCTAssertEqual(source(), "Compi") // No Direct work or follow-up needed.
        XCTAssertEqual(source(source: "OMP"), "OMP")
        XCTAssertNil(source(allowed: nil))
        XCTAssertNil(source(allowed: false))
        XCTAssertNil(source(owner: UUID()))
        XCTAssertNil(source(revision: "two"))
        XCTAssertNil(source(source: "Haste"))
        XCTAssertNil(source(source: "Unknown"))
        XCTAssertNil(source(harness: "Terminal"))
        XCTAssertNil(source(harness: "OMP", updated: 0))
        XCTAssertNil(source(unavailable: ["Compi"]))
        XCTAssertNil(source(historyOnly: true))
        for state in ["idle", "waiting", "working", "failed", "cancelled", "unknown"] {
            XCTAssertNil(source(state), state)
        }
        XCTAssertNil(AgentAnswer.source(for: ref, in: nil, allowed: true))
    }

    func testAnswerRepliesAreSingleUseAndCannotOutliveTheirRead() {
        let ref = WorkRef(machine: "Mac", id: "task", revision: "one", pairingID: UUID())
        var read = AgentAnswer(ref: ref, source: "OMP")
        let id = read.id
        read.receive(version: 2, id: id, work: ref.id, revision: ref.revision, text: "wrong version")
        read.receive(version: 1, id: id, work: "other", revision: ref.revision, text: "other task")
        read.receive(version: 1, id: id, work: ref.id, revision: "two", text: "new turn")
        XCTAssertEqual(read.state, .loading)
        read.expire()
        read.receive(version: 1, id: id, work: ref.id, revision: ref.revision, text: "too late")
        XCTAssertEqual(read.state, .unavailable)

        var reopened = AgentAnswer(ref: ref, source: "OMP")
        reopened.receive(version: 1, id: id, work: ref.id, revision: ref.revision, text: "previous read")
        XCTAssertEqual(reopened.state, .loading)
        let current = reopened.id
        reopened.receive(version: 1, id: current, work: ref.id, revision: ref.revision, text: "new read")
        reopened.receive(version: 1, id: current, work: ref.id, revision: ref.revision, text: "duplicate")
        XCTAssertEqual(reopened.state, .received("new read"))
    }

    func testAnswerRejectsMissingBlankNULAndExcessUTF8WithoutTruncating() {
        let ref = WorkRef(machine: "Mac", id: "task", revision: "one", pairingID: UUID())
        func result(_ text: String?) -> AgentAnswer.State {
            var read = AgentAnswer(ref: ref, source: "Compi")
            let id = read.id
            read.receive(version: 1, id: id, work: ref.id, revision: ref.revision, text: text)
            return read.state
        }
        let limit = String(repeating: "é", count: 12 * 1024)
        XCTAssertEqual(result(limit), .received(limit))
        for text in [nil, "", " \t\n\u{2003}", "answer\0tail", limit + "x"] {
            XCTAssertEqual(result(text), .unavailable)
        }
        let plain = "  Example:\n[link](example:untrusted)\n"
        XCTAssertEqual(result(plain), .received(plain))
    }

    func testNotificationOpeningRejectsRevocationNewTurnsAndOtherPairings() {
        let ref = WorkRef(machine: "Mac", id: "task", revision: "one", pairingID: UUID())
        func open(_ current: WorkRef?, view: Bool = true, followUp: Bool = true, canReply: Bool = true) -> WorkOpening {
            WorkOpening.resolve(ref, current: current, viewingAllowed: view, followUp: followUp, canFollowUp: canReply)
        }
        XCTAssertEqual(open(ref, followUp: false), .review)
        XCTAssertEqual(open(ref), .draft)
        XCTAssertEqual(open(nil), .changed)
        XCTAssertEqual(open(ref, view: false), .revoked)
        XCTAssertEqual(open(ref, view: false, followUp: false), .revoked)
        XCTAssertEqual(open(ref, canReply: false), .cannotReply)
        XCTAssertEqual(open(ref, followUp: false, canReply: false), .review)
        XCTAssertEqual(open(WorkRef(machine: "Mac", id: "task", revision: "two", pairingID: ref.pairingID)), .changed)
        XCTAssertEqual(open(WorkRef(machine: "Mac", id: "task", revision: "one", pairingID: UUID())), .changed)
    }

    func testAnswerRequiresExactSessionRevisionAndChoice() throws {
        var feed = try snapshot()
        let ref = feed.items[0].ref(on: feed.machine)
        XCTAssertTrue(feed.permits(ref, action: .answer, text: "New", direct: true))
        XCTAssertFalse(feed.permits(ref, action: .answer, text: "New", direct: false))
        XCTAssertFalse(feed.permits(ref, action: .answer, text: "New ", direct: true))
        XCTAssertFalse(feed.permits(ref, action: .followUp, text: "New", direct: true))
        let other = feed.items[0].ref(on: "other")
        XCTAssertFalse(feed.permits(other, action: .answer, text: "New", direct: true))
        feed.items[0].revision = "r2"
        XCTAssertFalse(feed.permits(ref, action: .answer, text: "New", direct: true))
        feed.items[0].action = "approve"
        XCTAssertNil(feed.items[0].operation)
        feed.items[0].action = "answer"
        feed.items[0].choices = ["New", "New"]
        XCTAssertNil(feed.items[0].operation)
    }

    func testFollowUpKeepsLiteralWordsAndCannotMoveToSameNamedSession() throws {
        var feed = try snapshot()
        let ref = feed.items[1].ref(on: feed.machine)
        var draft = WorkDraft(ref: ref, text: "Haste, Dictate:")
        draft.append("Show my apps")
        XCTAssertEqual(draft.text, "Haste, Dictate: Show my apps")
        XCTAssertTrue(feed.permits(draft.ref, action: .followUp, text: draft.text, direct: true))
        for invalid in ["  \n", "a\0b", String(repeating: "é", count: 2049)] {
            XCTAssertFalse(feed.permits(ref, action: .followUp, text: invalid, direct: true))
        }
        feed.items[1].state = "working"
        XCTAssertFalse(feed.permits(ref, action: .followUp, text: draft.text, direct: true))
        feed.items.removeLast()
        feed.items[0].state = "idle"
        feed.items[0].action = "follow_up"
        feed.items[0].choices = []
        XCTAssertFalse(feed.permits(ref, action: .followUp, text: draft.text, direct: true))
        feed.items.append(feed.items[0])
        XCTAssertFalse(feed.valid)
    }

    func testPCActivityUsesOnlyLiveCompiFollowUpsAndHasteStops() throws {
        let json = """
        {"machine":"workstation","sources":["Haste","Compi"],"unavailable":[],"cleanup":true,"items":[
          {"id":"compi:0123456789abcdef:chat","revision":"r1","title":"Build","source":"Compi","harness":"OMP",
           "state":"finished","detail":"Turn ended","updated_ms":123,"workers":[],"action":"follow_up","choices":[],
           "evidence":{"steps":["Finished"],"files":[{"name":"main.rs","edited":true,"added":1,"removed":0}]}},
          {"id":"haste:job","revision":"1","title":"Compile","source":"Haste","harness":"Haste",
           "state":"working","detail":"Running","updated_ms":124,"workers":[],"action":"stop","choices":[]}
        ],"history":[
          {"id":"compi:0123456789abcdef:chat","revision":"r1","title":"Build","source":"Compi","harness":"OMP",
           "state":"finished","detail":"Turn ended","updated_ms":123,"workers":[],"action":null,"choices":[]}
        ]}
        """
        var feed = try JSONDecoder().decode(WorkFeed.self, from: Data(json.utf8))
        feed.pairingID = UUID()
        XCTAssertTrue(feed.valid)
        let chat = feed.ref(feed.items[0])
        XCTAssertTrue(feed.items[0].supportsPCAction)
        XCTAssertTrue(feed.permits(chat, action: .followUp, text: "Dictate: check it again", direct: true))
        XCTAssertFalse(feed.permits(chat, action: .followUp, text: "Retry", direct: false))
        XCTAssertTrue(feed.items[1].supportsPCAction)
        XCTAssertTrue(feed.permits(feed.ref(feed.items[1]), action: .stop, text: "stop", direct: true))
        XCTAssertFalse(try XCTUnwrap(feed.history?.first).supportsPCAction)
        feed.items[0].revision = "r2"
        XCTAssertFalse(feed.permits(chat, action: .followUp, text: "Retry", direct: true))
        feed.items[0].state = "waiting"
        feed.items[0].action = "answer"
        feed.items[0].choices = ["Deny", "Approve"]
        XCTAssertFalse(feed.items[0].supportsPCAction)
        feed.items[1].state = "waiting"
        feed.items[1].action = "answer"
        feed.items[1].choices = ["Deny", "Approve"]
        XCTAssertFalse(feed.items[1].supportsPCAction)
    }

    func testStopIsBoundToAnOptedInRunningTerminalTurn() {
        let item = WorkItem(id: "one", revision: "turn", title: "Build", source: "OMP", harness: "OMP",
                            model: nil, project: nil, state: "working", detail: "", updated_ms: 0,
                            workers: [], action: "stop", choices: [])
        var feed = WorkFeed(machine: "mac", items: [item], sources: ["OMP"], unavailable: [])
        let ref = item.ref(on: feed.machine)
        XCTAssertTrue(feed.permits(ref, action: .stop, text: "stop", direct: true))
        XCTAssertFalse(feed.permits(ref, action: .stop, text: "stop", direct: false))
        XCTAssertFalse(feed.permits(ref, action: .stop, text: "another", direct: true))
        feed.items[0].revision = "next"
        XCTAssertFalse(feed.permits(ref, action: .stop, text: "stop", direct: true))
        feed.items[0].state = "finished"
        XCTAssertNil(feed.items[0].operation)
    }

    func testHastePlanIsAnExactDecisionAndStopOnlyAppliesToTheNewRunningRevision() {
        let plan = WorkItem(id: "haste:request", revision: "plan", title: "Restore layout", source: "Haste", harness: "Haste",
                            model: nil, project: nil, state: "waiting", detail: "Plan: Update the pane layout and test it.",
                            updated_ms: 0, workers: [], action: "answer", choices: ["No, cancel", "Yes, run plan"])
        var feed = WorkFeed(machine: "mac", items: [plan], sources: ["Haste"], unavailable: [], cleanup: true)
        let ref = plan.ref(on: feed.machine)
        XCTAssertTrue(feed.permits(ref, action: .answer, text: "Yes, run plan", direct: true))
        XCTAssertTrue(feed.permits(ref, action: .answer, text: "No, cancel", direct: true))
        XCTAssertFalse(feed.permits(ref, action: .answer, text: "Approve", direct: true))
        XCTAssertFalse(feed.permits(ref, action: .answer, text: "Yes, run plan", direct: false))
        feed.items[0].choices = []
        feed.items[0].action = nil
        XCTAssertNil(feed.items[0].operation)
        XCTAssertTrue(feed.permits(ref, action: .dismiss, text: "dismiss", direct: true))
        feed.items[0].revision = "run"
        feed.items[0].state = "working"
        feed.items[0].action = "stop"
        XCTAssertFalse(feed.permits(ref, action: .stop, text: "stop", direct: true))
        XCTAssertTrue(feed.permits(feed.items[0].ref(on: feed.machine), action: .stop, text: "stop", direct: true))
    }

    func testFolderChoiceCannotBecomeAPlanOrAnswerANewerPrompt() {
        let prompt = WorkItem(id: "haste:request", revision: "2-choice", title: "Software setup",
                              source: "Haste", harness: "Haste", model: nil, project: nil,
                              state: "waiting", detail: "Download to", updated_ms: 0, workers: [],
                              action: "answer", choices: ["Downloads", "Applications", "Cancel"])
        var feed = WorkFeed(machine: "mac", items: [prompt], sources: ["Haste"], unavailable: [])
        let ref = prompt.ref(on: feed.machine)
        XCTAssertTrue(feed.permits(ref, action: .answer, text: "Downloads", direct: true))
        XCTAssertFalse(feed.permits(ref, action: .answer, text: "Yes, run plan", direct: true))
        feed.items[0].revision = "3-choice"
        XCTAssertFalse(feed.permits(ref, action: .answer, text: "Downloads", direct: true))
        feed.items[0].detail = "Plan: Download"
        feed.items[0].choices = ["No, cancel", "Yes, run plan"]
        XCTAssertFalse(feed.items[0].isPlan)
        XCTAssertNil(feed.items[0].operation)
    }

    func testHistorySurvivesActivityCleanupButNotMacDeletionOrAChangeOfTurn() throws {
        var feed = try snapshot()
        feed.cleanup = true
        feed.items[1].state = "finished"
        let result = try XCTUnwrap(feed.recentResults.first)
        let ref = result.ref(on: feed.machine)
        XCTAssertNil(result.operation)
        feed.history = [result]
        XCTAssertTrue(feed.valid)
        XCTAssertEqual(feed.reviewTarget(for: result), ref)
        feed.items[1].revision = "next"
        XCTAssertNil(feed.reviewTarget(for: result))
        feed.items.removeAll()
        let restored = try JSONDecoder().decode(WorkFeed.self, from: JSONEncoder().encode(feed))
        XCTAssertEqual(restored.recentResults, [result])
        XCTAssertNil(restored.item(ref))
        XCTAssertFalse(restored.permits(ref, action: .followUp, text: "More", direct: true))
        XCTAssertFalse(restored.permits(ref, action: .dismiss, text: "dismiss", direct: true))
        var newlyReported = restored
        newlyReported.history?[0].state = "failed"
        XCTAssertNil(newlyReported.alert(comparedTo: restored, viewing: nil))
        feed.items = [result]
        feed.history = []
        XCTAssertTrue(feed.recentResults.isEmpty)
        feed.history = nil
        XCTAssertEqual(feed.recentResults, [result])
    }

    func testHistoryRejectsActionableActiveAndAmbiguousReceipts() throws {
        var feed = try snapshot()
        feed.history = [feed.items[0]]
        XCTAssertFalse(feed.valid)
        var result = feed.items[1]
        result.state = "finished"
        feed.history = [result]
        XCTAssertFalse(feed.valid)
        result.action = nil
        result.state = "working"
        feed.history = [result]
        XCTAssertFalse(feed.valid)
        result.state = "failed"
        feed.history = [result, result]
        XCTAssertFalse(feed.valid)
    }

    func testClearBindsOnlyDisplayedTerminalResultsAndSplitsOnEncodedBytes() throws {
        let states = ["waiting", "working", "finished", "cancelled", "failed", "unknown", "idle"]
        let items = (0..<140).map { number in
            WorkItem(id: "task-\(number)", revision: String(repeating: "é\"/", count: 18), title: "Build", source: "OMP",
                     harness: "OMP", model: nil, project: nil, state: states[number % states.count], detail: "",
                     updated_ms: 0, workers: [], action: nil, choices: [])
        }
        var feed = WorkFeed(machine: "mac", items: items, sources: ["OMP"], unavailable: [], cleanup: true)
        let displayed = Array(items.dropLast(7))
        let batches = WorkFeed.resultBatches(displayed, on: feed.machine)
        XCTAssertGreaterThan(batches.count, 1)
        var seen: [String] = []
        for (ref, text) in batches {
            XCTAssertLessThanOrEqual(text.utf8.count, 4096)
            let pairs = try JSONDecoder().decode([[String]].self, from: Data(text.utf8))
            XCTAssertEqual(pairs.first, [ref.id, ref.revision])
            XCTAssertTrue(feed.permits(ref, action: .clear, text: text, direct: true))
            XCTAssertFalse(feed.permits(ref, action: .clear, text: text, direct: false))
            seen.append(contentsOf: pairs.map { $0[0] })
        }
        let terminal = Set(["finished", "failed", "cancelled", "unknown"])
        XCTAssertEqual(seen, displayed.filter { terminal.contains($0.state) }.map(\.id))
        let first = try XCTUnwrap(batches.first)
        feed.items[3].revision = "changed"
        XCTAssertFalse(feed.permits(first.ref, action: .clear, text: first.text, direct: true))
        feed.cleanup = nil
        XCTAssertFalse(feed.permits(first.ref, action: .dismiss, text: "dismiss", direct: true))
    }

    func testCommandActivityRoutesOnlyTaskPhasesAndRejectsMalformedLinks() throws {
        let key = String(repeating: "ba", count: 32)
        var state = HasteActivityAttributes.ContentState(phase: .approval, reference: key, plan: true)
        let url = try XCTUnwrap(state.reviewURL)
        XCTAssertEqual(ReviewLink.command.key(in: url), key)
        XCTAssertNil(ReviewLink.command.key(in: url.appending(queryItems: [URLQueryItem(name: "action", value: "approve")])))
        XCTAssertNil(ReviewLink.work.key(in: url))
        state.reference = "task title"
        XCTAssertNil(state.reviewURL)
        for phase in [HasteActivityAttributes.ContentState.Phase.running, .done, .error] {
            state = .init(phase: phase, reference: key, plan: true)
            XCTAssertEqual(state.reviewURL, url)
            XCTAssertNil(state.planReference)
        }
        XCTAssertNil(HasteActivityAttributes.ContentState(phase: .listening, reference: key).reviewURL)
        XCTAssertNil(HasteActivityAttributes.ContentState(phase: .finishing, reference: key).reviewURL)
    }

    func testReportedEvidenceRejectsPartialCountsAndUntrustedLinks() throws {
        var feed = try snapshot()
        let path = "https://github.com/org-name/my.repo/pull/42"
        let evidence = #"{"steps":["Test"],"passed":4,"failed":1,"changes":{"files":2,"added":26,"removed":12}}"#
        feed.items[0].evidence = try JSONDecoder().decode(WorkEvidence.self, from: Data(evidence.utf8))
        XCTAssertEqual(feed.items[0].evidence?.changes, .init(files: 2, added: 26, removed: 12))
        feed.items[0].evidence?.artifact = path
        XCTAssertTrue(feed.valid)
        XCTAssertEqual(feed.items[0].evidence?.pullRequest?.absoluteString, path)
        for invalid in [path + "?url=evil", path + "/files", "https://github.com@elsewhere.com/a/b/pull/1",
                        "https://github.com/a/../pull/2", "https://github.com/a/b/pull/01", path + "\n"] {
            feed.items[0].evidence?.artifact = invalid
            XCTAssertFalse(feed.valid, invalid)
        }
        feed.items[0].evidence = .init(steps: [], passed: 22)
        XCTAssertFalse(feed.valid)
        feed.items[0].evidence = .init(steps: [], passed: -1, failed: 0)
        XCTAssertFalse(feed.valid)
    }

    func testFileActivityDecodesOldReportsAndPreservesDistinctBasenames() throws {
        let decoder = JSONDecoder()
        var feed = try snapshot()
        let old = #"{"steps":["Edit"],"changes":{"files":2,"added":26,"removed":12}}"#
        feed.items[0].evidence = try decoder.decode(WorkEvidence.self, from: Data(old.utf8))
        XCTAssertTrue(feed.valid)
        XCTAssertEqual(feed.items[0].evidence?.hasFiles, false)

        let report = #"""
        {"steps":["Read","Edit"],"more_files":true,"files":[
            {"name":"main.rs","edited":true,"added":0,"removed":1000000},
            {"name":"main.rs","edited":true},
            {"name":"Build Settings-2.xcconfig","edited":false}
        ]}
        """#
        let evidence = try decoder.decode(WorkEvidence.self, from: Data(report.utf8))
        feed.items[0].evidence = evidence
        XCTAssertTrue(feed.valid)
        XCTAssertEqual(evidence.more_files, true)
        XCTAssertEqual(evidence.files, [.init(name: "main.rs", edited: true, added: 0, removed: 1_000_000),
                                        .init(name: "main.rs", edited: true),
                                        .init(name: "Build Settings-2.xcconfig", edited: false)])
    }

    func testFileActivityRejectsPathsSensitiveNamesAndOversizedHistory() throws {
        var feed = try snapshot()
        for name in ["", ".gitconfig", " file", "file ", "a..b", "src/main.rs", "src\\main.rs", "A.swift\n",
                     "résumé.txt", "a\u{202E}txt", "MyCredential.swift", "SECRET.txt", "passwords.csv",
                     "AccessToken.json", "private.pem", "id_ed25519.pub", "sk-example", "github_pat_test",
                     "local.env.dev", "release.P12", "signing.key", "env", "key", "passwd", "SHADOW", String(repeating: "a", count: 97)] {
            feed.items[0].evidence = .init(steps: [], files: [.init(name: name, edited: false)])
            XCTAssertFalse(feed.valid, name)
        }
        feed.items[0].evidence = .init(steps: [], more_files: true)
        XCTAssertFalse(feed.valid)
        feed.items[0].evidence = nil
        var result = feed.items[1]
        result.state = "finished"
        result.action = nil
        let files = (10...33).map { WorkEvidence.FileActivity(name: String(repeating: "a", count: 94) + String($0), edited: false) }
        result.evidence = .init(steps: [], files: files, more_files: true)
        feed.history = [result]
        XCTAssertTrue(feed.valid)
        feed.history?[0].evidence?.files?.append(.init(name: "extra.swift", edited: false))
        XCTAssertFalse(feed.valid)
    }

    func testFileActivityRejectsPartialCountsReadDeltasAndMissingOperation() throws {
        var feed = try snapshot()
        for file in [WorkEvidence.FileActivity(name: "a.rs", edited: true, added: 1),
                     .init(name: "a.rs", edited: true, removed: 1),
                     .init(name: "a.rs", edited: true, added: 1_000_001, removed: 0),
                     .init(name: "a.rs", edited: true, added: 0, removed: 1_000_001),
                     .init(name: "a.rs", edited: false, added: 0, removed: 0)] {
            feed.items[0].evidence = .init(steps: [], files: [file])
            XCTAssertFalse(feed.valid)
        }
        for json in [#"{"steps":[],"files":[{"name":"a.rs"}]}"#,
                     #"{"steps":[],"files":[{"name":"a.rs","edited":true,"added":-1,"removed":2}]}"#] {
            XCTAssertThrowsError(try JSONDecoder().decode(WorkEvidence.self, from: Data(json.utf8)))
        }
    }

    func testPushRotationAndOptOutIgnoreSupersededConfirmations() {
        var registration = PushSubscription()
        XCTAssertFalse(registration.acknowledge(enabled: true))
        XCTAssertTrue(registration.submit("01ab"))
        XCTAssertFalse(registration.submit("01ab"))
        XCTAssertTrue(registration.submit("02ab"))
        XCTAssertFalse(registration.acknowledge(enabled: true))
        XCTAssertFalse(registration.enabled)
        XCTAssertTrue(registration.acknowledge(enabled: false))
        XCTAssertFalse(registration.enabled)
        XCTAssertTrue(registration.submit("02ab"))
        XCTAssertTrue(registration.acknowledge(enabled: true))
        XCTAssertTrue(registration.enabled)
        XCTAssertFalse(registration.submit("02ab"))
        XCTAssertTrue(registration.submit("03ab"))
        XCTAssertTrue(registration.submit(""))
        XCTAssertFalse(registration.acknowledge(enabled: true))
        XCTAssertFalse(registration.enabled)
        XCTAssertTrue(registration.acknowledge(enabled: false))
        XCTAssertFalse(registration.acknowledge(enabled: true))
        XCTAssertFalse(registration.enabled)
    }

    func testNotificationIsBoundToPairingMachineAndExactTurn() {
        let key = "2e30901b9e6ead1dc3fea73bfd88996a56a28571c7dad1b34a5a3e6a2189c8d5"
        func target(_ key: String, pairing: String = "paired", machine: String = "mac",
                    id: String = "work", revision: String = "r1", state: String = "waiting") -> WorkRef? {
            let item = WorkItem(id: id, revision: revision, title: "Same title", source: "OMP", harness: "OMP",
                                model: nil, project: nil, state: state, detail: "", updated_ms: 0,
                                workers: [], action: nil, choices: [])
            let feed = WorkFeed(machine: machine, items: [item], sources: ["OMP"], unavailable: [])
            return feed.notificationTarget(key, pairingToken: pairing)
        }
        XCTAssertEqual(target(key), WorkRef(machine: "mac", id: "work", revision: "r1"))
        XCTAssertNil(target(key, pairing: "repaired"))
        XCTAssertNil(target(key, machine: "other"))
        XCTAssertNil(target(key, id: "other"))
        XCTAssertNil(target(key, revision: "r2"))
        XCTAssertNil(target(key, state: "working"))
        XCTAssertNil(target(key.uppercased()))
        XCTAssertNil(target("work"))
    }

    func testLiveActivityLinksOnlyExposeTheCurrentOpaqueReference() throws {
        let key = String(repeating: "af", count: 32)
        func link(_ ref: String?, phase: WorkLiveAttributes.ContentState.Phase = .working) -> URL? {
            WorkLiveAttributes.ContentState(phase: phase, reference: ref, steps: 2, workers: 3,
                                            passed: 7, failed: 0).reviewURL
        }
        XCTAssertEqual(link(key)?.absoluteString, "haste-work://review/\(key)")
        XCTAssertNil(link(key, phase: .unavailable))
        XCTAssertNil(link(nil))
        XCTAssertNil(link("work"))
        XCTAssertNil(link(String(key.dropLast()) + "?"))
        XCTAssertNil(link(key.uppercased()))
    }

    func testIdenticalMacTaskAndRevisionCannotReceiveAnotherPairingsAnswer() throws {
        var first = try snapshot()
        first.pairingID = UUID()
        var second = first
        second.pairingID = UUID()
        let target = first.ref(first.items[0])
        let answer = try XCTUnwrap(first.items[0].choices.first)
        XCTAssertTrue(first.permits(target, action: .answer, text: answer, direct: true))
        XCTAssertFalse(second.permits(target, action: .answer, text: answer, direct: true))
        XCTAssertNil(second.item(target))
        let wire = try JSONEncoder().encode(first)
        XCTAssertNil(try JSONDecoder().decode(WorkFeed.self, from: wire).pairingID)
    }

    func testWorkerRequestRequiresActiveSessionAndActiveWorkers() {
        func canWatch(source: String = "OMP", session: String = "working", workers: [String]) -> Bool {
            WorkItem(id: "pane", revision: "r1", title: "Build", source: source, harness: source,
                     model: nil, project: nil, state: session, detail: "", updated_ms: 0,
                     workers: workers.map { .init(name: "Test", model: nil, state: $0) },
                     action: nil, choices: []).canWatchWorkers
        }
        XCTAssertTrue(canWatch(workers: ["finished", "working"]))
        XCTAssertFalse(canWatch(workers: []))
        XCTAssertFalse(canWatch(workers: ["waiting", "finished"]))
        XCTAssertFalse(canWatch(session: "waiting", workers: ["working"]))
        XCTAssertFalse(canWatch(source: "Haste", workers: ["working"]))
    }

    func testQuestionChangedWithoutStateChangeNotifiesButRevisionChurnDoesNot() throws {
        let old = try snapshot()
        let offline = WorkFeed(machine: old.machine, items: [], sources: [], unavailable: ["Compi"])
        XCTAssertNil(old.alert(comparedTo: offline, viewing: nil))
        var next = old
        next.items[0].revision = "r2"
        XCTAssertNil(next.alert(comparedTo: old, viewing: nil))
        next.items[0].detail = "Which color?"
        let ref = next.items[0].ref(on: next.machine)
        XCTAssertEqual(next.alert(comparedTo: old, viewing: nil)?.ref, ref)
        XCTAssertNil(next.alert(comparedTo: old, viewing: ref))
        next.items[0].detail = old.items[0].detail
        next.items[0].choices = ["Blue", "Green"]
        XCTAssertEqual(next.alert(comparedTo: old, viewing: nil)?.ref, ref)
        XCTAssertNil(next.alert(comparedTo: next, viewing: nil))
        next.items[0].revision = "r2\0working"
        XCTAssertFalse(next.valid)
    }

    func testForegroundAlertsSkipBaselineProgressViewedItemAndRepeats() throws {
        var old = try snapshot()
        XCTAssertNil(old.alert(comparedTo: nil, viewing: nil))
        old.items[0].state = "working"
        var next = old
        next.items[0].revision = "r2"
        next.items[0].detail = "Checking"
        XCTAssertNil(next.alert(comparedTo: old, viewing: nil))
        for state in ["waiting", "failed", "finished"] {
            next.items[0].state = state
            XCTAssertEqual(next.alert(comparedTo: old, viewing: nil)?.needsAttention, state != "finished")
            XCTAssertNil(next.alert(comparedTo: old, viewing: old.items[0].ref(on: old.machine)))
            XCTAssertNil(next.alert(comparedTo: next, viewing: nil))
        }
        next.items[0].state = "unrecognized"
        XCTAssertEqual(next.items[0].group, .unknown)
        XCTAssertNil(next.alert(comparedTo: old, viewing: nil))
    }
}
