import Foundation

/// A kind of system that DSX runs, any number of which may be installed. A kind that is added is
/// one more entry of `all`.
public struct Kind: Hashable, Sendable {
    public let tag: String
    public let program: String

    public static let all = [Kind(tag: "dsl", program: "dsl")]
}

/// What went wrong, as the subsystem's program or the system says it.
public struct Failure: Error, Equatable {
    public let why: String
    public init(_ why: String) { self.why = why }
}

/// A subsystem as the app speaks to it.
public protocol Subsystem: Sendable {
    /// Has it do something, and gives what it printed once it did. It throws a `Failure` with
    /// what it said.
    @discardableResult
    func run(_ words: [String]) async throws -> String
    /// What it has, now and at each change, until the reader stops or the program ends.
    func follow() -> AsyncThrowingStream<String, Error>
}

/// Reads a pipe to its end on a thread of its own.
private final class Reading: @unchecked Sendable {
    let pipe = Pipe()
    private var data = Data()
    private let reading = DispatchGroup()

    func start() {
        DispatchQueue.global(qos: .userInitiated).async(group: reading) { [self] in
            data = pipe.fileHandleForReading.readDataToEndOfFile()
        }
    }

    func end() -> Data {
        reading.wait()
        return data
    }
}

/// A subsystem's own program, installed beside this app.
public struct SubsystemProgram: Subsystem {
    private let path: URL
    /// The folder of another state than the user's own.
    private let state: String?

    public init(folder: URL, kind: Kind, state: String?) {
        path = folder.appendingPathComponent(kind.program)
        self.state = state
    }

    private func process(_ words: [String]) -> Process {
        let process = Process()
        process.executableURL = path
        process.arguments = (state.map { ["--state", $0] } ?? []) + words
        return process
    }

    private func failure(_ error: Error) -> Failure {
        Failure("\(path.path): \(error.localizedDescription)")
    }

    @discardableResult
    public func run(_ words: [String]) async throws -> String {
        let process = self.process(words)
        let printed = Reading()
        let said = Pipe()
        process.standardInput = FileHandle.nullDevice
        process.standardOutput = printed.pipe
        process.standardError = said
        return try await withCheckedThrowingContinuation { (done: CheckedContinuation<String, Error>) in
            DispatchQueue.global(qos: .userInitiated).async {
                do {
                    try process.run()
                } catch {
                    done.resume(throwing: failure(error))
                    return
                }
                // Both are read at once: a full pipe that nobody reads would stop the program.
                printed.start()
                let error = said.fileHandleForReading.readDataToEndOfFile()
                let output = printed.end()
                process.waitUntilExit()
                if process.terminationStatus == 0 {
                    done.resume(returning: String(decoding: output, as: UTF8.self))
                } else {
                    let why = String(decoding: error, as: UTF8.self)
                    done.resume(throwing: Failure(why.trimmingCharacters(in: .whitespacesAndNewlines)))
                }
            }
        }
    }

    public func follow() -> AsyncThrowingStream<String, Error> {
        AsyncThrowingStream { lines in
            let process = self.process(["settings", "--json", "--watch"])
            let input = Pipe()
            let output = Pipe()
            process.standardInput = input
            process.standardOutput = output
            process.standardError = FileHandle.nullDevice
            do {
                try process.run()
            } catch {
                lines.finish(throwing: failure(error))
                return
            }
            // The program goes on until its input ends: when the reader stops, or when this app
            // is gone however that ended.
            lines.onTermination = { _ in _ = try? input.fileHandleForWriting.close() }
            Thread.detachNewThread {
                var pending = Data()
                while true {
                    let read = output.fileHandleForReading.availableData
                    if read.isEmpty { break }
                    pending.append(read)
                    while let end = pending.firstIndex(of: 0x0A) {
                        lines.yield(String(decoding: pending[pending.startIndex..<end], as: UTF8.self))
                        pending.removeSubrange(pending.startIndex...end)
                    }
                }
                process.waitUntilExit()
                lines.finish()
            }
        }
    }
}
