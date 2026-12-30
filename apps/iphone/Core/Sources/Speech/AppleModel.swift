import FoundationModels
import StenoKit

/// The language model that comes with the system. It needs no download.
public struct AppleModel: CleaningModel {
    public init() {}

    public var isAvailable: Bool { SystemLanguageModel.default.isAvailable }

    public func answer(_ prompt: String, instructions: String) async throws -> String {
        // The normal guardrails refuse to repeat much of what people really say.
        let model = SystemLanguageModel(useCase: .general, guardrails: .permissiveContentTransformations)
        let session = LanguageModelSession(model: model, instructions: instructions)
        do {
            return try await session.respond(to: prompt, options: GenerationOptions(samplingMode: .greedy)).content
        } catch {
            throw Self.isHeldBack(error) ? HeldBack() : error
        }
    }

    private static func isHeldBack(_ error: any Error) -> Bool {
        if #available(iOS 27, macOS 27, macCatalyst 27, *), case LanguageModelError.rateLimited = error { return true }
        // What iOS 26 says.
        if case LanguageModelSession.GenerationError.rateLimited = error { return true }
        return false
    }
}
