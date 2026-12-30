import Foundation
import FoundationModels

// The C side of Apple's own language model, called from `src/apple_model.rs`. The numbers are the ones it reads there.

/// 0: ready, 1: this Mac can't run it, 2: Apple Intelligence is off, 3: still downloading, 4: macOS is too old.
@_cdecl("steno_model_state")
public func state() -> Int32 {
    guard #available(macOS 26, *) else { return 4 }
    return switch SystemLanguageModel.default.availability {
    case .available: 0
    case .unavailable(.deviceNotEligible): 1
    case .unavailable(.appleIntelligenceNotEnabled): 2
    case .unavailable: 3
    }
}

/// Starts an answer and returns a handle for `steno_model_stop`. `done` is called exactly once, on any thread, with 0 and
/// the answer or with the number of what went wrong.
@_cdecl("steno_model_ask")
public func ask(
    instructions: UnsafePointer<CChar>, prompt: UnsafePointer<CChar>, context: UnsafeMutableRawPointer,
    done: @escaping @Sendable @convention(c) (UnsafeMutableRawPointer, Int32, UnsafePointer<CChar>) -> Void
) -> UnsafeMutableRawPointer {
    let (instructions, prompt, context) = (String(cString: instructions), String(cString: prompt), UInt(bitPattern: context))
    let task = Task.detached(priority: .userInitiated) {
        let (code, text) = await answer(instructions, prompt)
        done(UnsafeMutableRawPointer(bitPattern: context)!, code, text)
    }
    return Unmanaged.passRetained(task as AnyObject).toOpaque()
}

/// Gets the model ready for a question with these instructions. Returns at once.
@_cdecl("steno_model_wake")
public func wake(instructions: UnsafePointer<CChar>) {
    guard #available(macOS 26, *) else { return }
    let instructions = String(cString: instructions)
    Task { await Next.shared.wake(instructions) }
}

/// Stops an answer that is still being made, and frees its handle.
@_cdecl("steno_model_stop")
public func stop(handle: UnsafeMutableRawPointer) {
    (Unmanaged<AnyObject>.fromOpaque(handle).takeRetainedValue() as! Task<Void, Never>).cancel()
}

/// A session that has read these instructions already. It answers some tenths of a second sooner than a new one.
@available(macOS 26, *)
private actor Next {
    static let shared = Next()
    private var ready: (instructions: String, session: LanguageModelSession)?

    func take(_ instructions: String) -> LanguageModelSession {
        defer { ready = nil }
        if let ready, ready.instructions == instructions { return ready.session }
        return make(instructions)
    }

    func wake(_ instructions: String) {
        let session = ready?.instructions == instructions ? ready!.session : make(instructions)
        session.prewarm()
        ready = (instructions, session)
    }

    private func make(_ instructions: String) -> LanguageModelSession {
        // Someone else's words come in, so the model may not refuse them for what they say.
        let model = SystemLanguageModel(useCase: .general, guardrails: .permissiveContentTransformations)
        return LanguageModelSession(model: model, instructions: instructions)
    }
}

/// 1: stopped, 2: too busy, try later, 3: too long, 4: the model won't answer this, 5: anything else.
private func answer(_ instructions: String, _ prompt: String) async -> (Int32, String) {
    guard #available(macOS 26, *) else { return (5, "") }
    let session = await Next.shared.take(instructions)
    // Every question gets a session of its own, so that no answer depends on an earlier one.
    defer { Task { await Next.shared.wake(instructions) } }
    do {
        let options = GenerationOptions(samplingMode: .greedy)
        let answer = try await session.respond(to: prompt, options: options).content
        return Task.isCancelled ? (1, "") : (0, answer)
    } catch {
        if Task.isCancelled { return (1, "") }
        if #available(macOS 27, *), let error = error as? LanguageModelError {
            return switch error {
            case .rateLimited, .timeout: (2, "")
            case .contextSizeExceeded: (3, "")
            case .guardrailViolation, .refusal, .unsupportedLanguageOrLocale: (4, "")
            default: (5, "")
            }
        }
        return switch error as? LanguageModelSession.GenerationError {
        case .rateLimited, .concurrentRequests: (2, "")
        case .exceededContextWindowSize: (3, "")
        case .guardrailViolation, .refusal, .unsupportedLanguageOrLocale: (4, "")
        default: (5, "")
        }
    }
}
