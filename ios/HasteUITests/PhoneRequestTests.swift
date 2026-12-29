import XCTest

final class PhoneRequestTests: XCTestCase {
    private let field = UUID()
    private let voice = PhoneRequest.Source.voice(.dictation)

    func testSuggestionsUseOnlyKnownCommandsOnTheRightMacAtTheRightTime() throws {
        let suite = UUID().uuidString
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let first = TaskUsage(pairing: UUID(), defaults: defaults)
        let second = TaskUsage(pairing: UUID(), defaults: defaults)
        XCTAssertNil(TaskSuggestion.matching(PhoneRequest("Dictate What’s running?")))
        XCTAssertNil(TaskSuggestion.matching(PhoneRequest("Read my private notes")))
        XCTAssertEqual(TaskSuggestion.matching(PhoneRequest("What's running on my Mac?")), .apps)
        first.record(.displays, hour: 8)
        first.record(.microphone, hour: 19)
        first.record(.microphone, hour: 20)
        XCTAssertEqual(first.ranked(expanded: true, brave: false, hour: 9).first, .displays)
        XCTAssertEqual(first.ranked(expanded: true, brave: false, hour: 21).first, .microphone)
        XCTAssertFalse(first.ranked(expanded: false, brave: false, hour: 9).contains(.displays))
        XCTAssertFalse(first.ranked(expanded: true, brave: false, hour: 9).contains(.brave))
        second.record(.tasks, hour: 8)
        XCTAssertEqual(second.ranked(expanded: true, brave: false, hour: 9).first, .tasks)
        first.clear()
        XCTAssertNotEqual(first.ranked(expanded: true, brave: false, hour: 9).first, .displays)
        XCTAssertEqual(second.ranked(expanded: true, brave: false, hour: 9).first, .tasks)
    }

    func testPCSuggestionsRespectGrantsEvenWhenUsageFavorsMacCommands() {
        let suite = UUID().uuidString
        guard let defaults = UserDefaults(suiteName: suite) else { return XCTFail("No preferences suite") }
        defer { defaults.removePersistentDomain(forName: suite) }
        let usage = TaskUsage(pairing: UUID(), defaults: defaults)
        usage.record(.brave, hour: 9)
        usage.record(.cpu, hour: 9)
        func suggestions(_ pc: PCControls?) -> [TaskSuggestion] {
            usage.ranked(expanded: true, brave: true, pc: pc, hour: 9)
        }
        XCTAssertTrue(suggestions(PCControls()).isEmpty)
        XCTAssertEqual(suggestions(PCControls(uptime: true)), [.uptime])
        XCTAssertEqual(suggestions(PCControls(media: true)), [.pauseSpotify])
        let readings = suggestions(PCControls(systemInfo: true))
        XCTAssertEqual(readings.first, .cpu)
        XCTAssertFalse(readings.contains(.brave))
        XCTAssertFalse(readings.contains(.pauseSpotify))
        XCTAssertFalse(suggestions(nil).contains(.cpu))
    }

    func testDictationKeepsEveryWordLiteralEvenWithoutAnEditor() {
        let recording = VoiceRecording(intent: .dictation, field: field)
        for words in ["Open Spotify", "Haste, open Spotify", "Dictate", "Dictate hello"] {
            let request = recording.request(words)
            XCTAssertEqual(request.text, words[...])
            XCTAssertEqual(request.target(preparation: .ready(field)), .dictation(field))
            XCTAssertEqual(recording.mode(for: words, preparation: .ready(field)), .dictation)
            for state in [nil, .noField(field, "No field"), .failed(field, "Protected"), .ready(UUID())] as [FieldPreparation?] {
                XCTAssertNil(request.target(preparation: state))
                XCTAssertEqual(recording.mode(for: words, preparation: state), .unconfirmed)
            }
            let edited = request.edited("Haste, show my tasks")
            XCTAssertEqual(edited.text, "Haste, show my tasks")
            XCTAssertEqual(edited.target(preparation: .ready(field)), .dictation(field))
            XCTAssertNil(edited.target(preparation: .noField(field, "None")))
        }
        XCTAssertNil(VoiceRecording(intent: .dictation, field: nil).request("Open Spotify").target(preparation: nil))
    }

    func testFieldVerdictControlsBothLiveWordsAndDelivery() {
        let recording = VoiceRecording(intent: .dictation, field: field)
        let words = "Open Spotify"
        let request = recording.request(words)
        for preparation in [nil, .failed(field, "Protected"), .ready(UUID()), .noField(UUID(), "No field")] as [FieldPreparation?] {
            XCTAssertEqual(recording.mode(for: words, preparation: preparation), .unconfirmed)
            XCTAssertNil(request.target(preparation: preparation))
        }
        XCTAssertEqual(recording.mode(for: words, preparation: .waiting(field)), .checking)
        XCTAssertNil(request.target(preparation: .waiting(field)))
        XCTAssertEqual(recording.mode(for: words, preparation: .ready(field)), .dictation)
        XCTAssertEqual(request.target(preparation: .ready(field)), .dictation(field))
        XCTAssertEqual(recording.mode(for: "Haste, open Spotify", preparation: .ready(field)), .dictation)
    }

    func testSwitchKeepsTheWholeRequestThroughReviewAndNeverRunsDictateAsACommand() {
        var recording = VoiceRecording(intent: .dictation, field: field)
        let words = "Show my tasks"
        XCTAssertEqual(recording.mode(for: words, preparation: .ready(field)), .dictation)
        recording.intent = .command
        for preparation in [nil, .waiting(field), .ready(field), .failed(field, "Denied")] as [FieldPreparation?] {
            XCTAssertEqual(recording.mode(for: words, preparation: preparation), .command)
            let request = recording.request(words)
            XCTAssertEqual(request.text, words[...])
            XCTAssertEqual(request.target(preparation: preparation), .command)
            XCTAssertEqual(request.edited("Show my apps").target(preparation: preparation), .command)
        }
        let command = VoiceRecording(intent: .command, field: nil)
        XCTAssertEqual(command.request(words).target(preparation: nil), .command)
        XCTAssertNil(command.request("Dictate private words").target(preparation: nil))
        XCTAssertEqual(recording.request("Dictate private words").target(preparation: .ready(field)), .dictation(field))
    }

    func testOnlySpeechWithDictationAccessDefaultsToTheCapturedField() {
        for input in ["Dictation test", "Open Spotify", "What’s playing?", "Please dictate hello",
                      "Dictated text", "Dictate-now", "Hasten", "Haste-now", "Haste", "Haste: ...",
                      "Hey Haste, open Spotify", "Say Haste, open Spotify"] {
            let spoken = PhoneRequest(input, source: voice, captured: field)
            XCTAssertEqual(spoken.target(preparation: .ready(field)), .dictation(field), input)
            XCTAssertEqual(spoken.text, input[...])
            XCTAssertNil(spoken.target(preparation: .noField(field, "No text field")), input)
            for source in [PhoneRequest.Source.typed, .voice(.command)] {
                let request = PhoneRequest(input, source: source)
                XCTAssertEqual(request.target(preparation: .ready(field)), .command, input)
                XCTAssertEqual(request.target(preparation: nil), .command, input)
                XCTAssertEqual(request.text, input[...])
            }
        }
    }

    func testHasteAddressesACommandEvenWhenFieldCheckFails() {
        let payload = "Open  Spotify, then say ‘Hi!’"
        for separator in [" ", "\t", ",", ".", ":", ";", "!", "?", " : ,  "] {
            for source in [PhoneRequest.Source.typed, .voice(.command)] {
                let request = PhoneRequest("  hAsTe\(separator)\(payload)  ", source: source, captured: field)
                XCTAssertEqual(request.target(preparation: .ready(field)), .command)
                XCTAssertEqual(request.target(preparation: .failed(field, "Protected")), .command)
                XCTAssertEqual(request.target(preparation: nil), .command)
                XCTAssertEqual(request.text, payload[...])
            }
        }
    }

    func testAddressCanIntroduceDictationButNotEscapeItsPayload() {
        for source in [PhoneRequest.Source.typed, .voice(.command)] {
            let request = PhoneRequest("Haste, dIcTaTe: Haste, open Spotify", source: source, captured: field)
            XCTAssertEqual(request.target(preparation: .ready(field)), .dictation(field))
            XCTAssertEqual(request.text, "Haste, open Spotify")
            XCTAssertNil(request.target(preparation: .noField(field, "No field")))
            XCTAssertNil(request.edited("Haste, dictate!").target(preparation: .ready(field)))
        }
    }

    func testShortcutsAreAlreadyCommands() {
        for input in ["Dictate: hello", "Haste, open Spotify"] {
            let shortcut = PhoneRequest(input, source: .shortcut)
            XCTAssertEqual(shortcut.target(preparation: .ready(field)), .command)
            XCTAssertEqual(shortcut.text, input[...])
        }
    }

    func testOnlyTheFirstPrefixAndItsSeparatorsAreStripped() {
        for payload in ["Dictate Open  Spotify, then say ‘Hi!’", "Haste, open Spotify"] {
            for separator in [" ", "\t", ",", ".", ":", ";", "!", "?", " : ,  "] {
                for source in [PhoneRequest.Source.typed, .voice(.command)] {
                    let request = PhoneRequest("  dIcTaTe\(separator)\(payload)  ", source: source, captured: field)
                    XCTAssertEqual(request.target(preparation: .ready(field)), .dictation(field), separator)
                    XCTAssertNil(request.target(preparation: .noField(field, "No text field")))
                    XCTAssertEqual(request.text, payload[...])
                }
            }
        }
    }

    func testDictationCannotBecomeACommandOrUseAnotherCapture() {
        for input in ["Open Spotify", "Dictate: Open Spotify"] {
            let request = PhoneRequest(input, source: voice, captured: field)
            XCTAssertNil(request.target(preparation: nil))
            XCTAssertNil(request.target(preparation: .waiting(field)))
            XCTAssertNil(request.target(preparation: .failed(field, "Protected")))
            XCTAssertNil(request.target(preparation: .ready(UUID())))
            XCTAssertNil(request.target(preparation: .noField(UUID(), "No text field")))
            let missing = PhoneRequest(input, source: voice)
            XCTAssertNil(missing.target(preparation: .ready(field)))
            XCTAssertNil(missing.target(preparation: .noField(field, "No text field")))
        }
        XCTAssertNil(PhoneRequest("Dictate hello", source: .voice(.command)).target(preparation: nil))
    }

    func testNoFieldReplyCannotReleaseSpeechAsACommand() {
        let request = PhoneRequest("Open Spotify", source: voice, captured: field)
        XCTAssertEqual(request.target(preparation: FieldPreparation(prepared: field, message: nil, noField: nil)), .dictation(field))
        XCTAssertNil(request.target(preparation: FieldPreparation(prepared: field, message: "No field", noField: true)))
        for flag in [nil, false] as [Bool?] {
            XCTAssertNil(request.target(preparation: FieldPreparation(prepared: field, message: "No field", noField: flag)))
        }
        for message in [nil, ""] as [String?] {
            XCTAssertNil(request.target(preparation: FieldPreparation(prepared: field, message: message, noField: true)))
        }
    }

    func testReviewEditsCannotTurnDictationIntoACommand() {
        let request = PhoneRequest("Open Spotify", source: voice, captured: field)
        let addressed = request.edited("Haste, open Spotify")
        XCTAssertNil(addressed.target(preparation: .failed(field, "Expired")))
        let revised = addressed.edited("What’s playing?")
        XCTAssertEqual(revised.target(preparation: .ready(field)), .dictation(field))
        XCTAssertNil(revised.target(preparation: nil))
        XCTAssertNil(revised.target(preparation: .noField(UUID(), "No field")))
        XCTAssertNil(revised.edited("Dictate hello").target(preparation: .ready(UUID())))
        XCTAssertNil(revised.edited("Dictate hello").target(preparation: .noField(field, "No field")))
    }

    func testBareDictateNeedsWordsEvenWhenAFieldIsReady() {
        for input in ["Dictate", " dictate!  ", "DICTATE: , ..."] {
            let request = PhoneRequest(input, source: .typed, captured: field)
            XCTAssertEqual(request.intent, .dictation)
            XCTAssertNil(request.target(preparation: .ready(field)))
            XCTAssertNil(request.target(preparation: .noField(field, "No field")))
        }
        XCTAssertNil(PhoneRequest(" \n").target(preparation: .ready(field)))
    }
}
