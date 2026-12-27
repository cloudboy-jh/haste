import XCTest

final class WorkFeedTests: XCTestCase {
    private func snapshot() throws -> WorkFeed {
        let json = #"{"machine":"owner","sources":["Compi"],"unavailable":[],"items":[{"id":"pane-a","revision":"r1","title":"Layout","detail":"Which layout?","harness":"OMP","source":"Compi","state":"waiting","updated_ms":123,"workers":[{"name":"Tests","state":"finished"}],"action":"answer","choices":["Previous","New"]},{"id":"pane-b","revision":"r1","title":"Layout","detail":"Idle","harness":"OMP","source":"Compi","state":"idle","updated_ms":0,"workers":[],"action":"follow_up","choices":[]}] }"#
        return try JSONDecoder().decode(WorkFeed.self, from: Data(json.utf8))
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

    func testReportedEvidenceRejectsPartialCountsAndUntrustedLinks() throws {
        var feed = try snapshot()
        let path = "https://github.com/org-name/my.repo/pull/42"
        feed.items[0].evidence = .init(steps: ["Test"], passed: 4, failed: 1, artifact: path)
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
