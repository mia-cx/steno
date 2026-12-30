/// A model that is loaded once, however many ask for it at the same time. Everybody waits for the same one, because two of
/// them don't fit in the memory of a phone, and the second would replace the first while that one already listens.
///
/// It belongs to the actor that uses it.
public final class Shared<Model> {
    public private(set) var model: Model?
    private var isBusy = false
    private var waiting: [CheckedContinuation<Void, Never>] = []

    public init() {}

    /// When this fails, the next one who waits tries it.
    public func load(isolation: isolated (any Actor)? = #isolation, _ make: () async throws -> Model) async rethrows {
        await enter()
        defer { leave() }
        if model == nil { model = try await make() }
    }

    /// Waits for a load that is going on, or that one would bring the model back.
    public func unload(isolation: isolated (any Actor)? = #isolation) async {
        await enter()
        model = nil
        leave()
    }

    private func enter(isolation: isolated (any Actor)? = #isolation) async {
        if isBusy { await withCheckedContinuation { waiting.append($0) } } else { isBusy = true }
    }

    /// Lets the next one in, in the order in which they came.
    private func leave() {
        if waiting.isEmpty { isBusy = false } else { waiting.removeFirst().resume() }
    }
}
