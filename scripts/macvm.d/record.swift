import AVFoundation
import Darwin
import Foundation
import ScreenCaptureKit

func fail(_ message: String) -> Never {
    FileHandle.standardError.write("macvm-record: \(message)\n".data(using: .utf8)!)
    exit(1)
}

let args = CommandLine.arguments
guard args.count >= 4, let seconds = Double(args[2]) else {
    fail("usage: macvm-record APP_NAME SECONDS OUT.mp4 [FPS]")
}
let appName = args[1]
let outputURL = URL(fileURLWithPath: args[3])
let fps = args.count > 4 ? Int32(args[4]) ?? 30 : 30

final class Recorder: NSObject, SCStreamOutput, SCStreamDelegate {
    private let queue = DispatchQueue(label: "macvm-record")
    private var stream: SCStream?
    private var writer: AVAssetWriter?
    private var input: AVAssetWriterInput?
    private var adaptor: AVAssetWriterInputPixelBufferAdaptor?
    private var started = false
    private var lastFrame: CVPixelBuffer?
    private var lastTime = CMTime.zero
    private var frames = 0
    private var finishing = false

    func start() async throws {
        let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true)
        let windows = content.windows.filter { $0.owningApplication?.applicationName == appName }
        guard let window = windows.max(by: { $0.frame.width * $0.frame.height < $1.frame.width * $1.frame.height }) else {
            let names = Set(content.windows.compactMap { $0.owningApplication?.applicationName }).sorted()
            fail("no on-screen window of \"\(appName)\"; apps with windows: \(names.joined(separator: ", "))")
        }
        let filter = SCContentFilter(desktopIndependentWindow: window)
        let scale = CGFloat(filter.pointPixelScale)
        let width = max(2, Int(filter.contentRect.width * scale) & ~1)
        let height = max(2, Int(filter.contentRect.height * scale) & ~1)

        try? FileManager.default.removeItem(at: outputURL)
        let writer = try AVAssetWriter(outputURL: outputURL, fileType: .mp4)
        let input = AVAssetWriterInput(mediaType: .video, outputSettings: [
            AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: width, AVVideoHeightKey: height,
        ])
        input.expectsMediaDataInRealTime = true
        adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: nil)
        writer.add(input)
        guard writer.startWriting() else { fail("writer failed: \(writer.error?.localizedDescription ?? "unknown")") }
        self.writer = writer
        self.input = input

        let config = SCStreamConfiguration()
        config.width = width
        config.height = height
        config.minimumFrameInterval = CMTime(value: 1, timescale: fps)
        config.queueDepth = 8
        let stream = SCStream(filter: filter, configuration: config, delegate: self)
        try stream.addStreamOutput(self, type: .screen, sampleHandlerQueue: queue)
        try await stream.startCapture()
        self.stream = stream
        print("recording \(appName) window \(window.windowID), \(width)x\(height) at up to \(fps) fps")
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, !finishing,
              let info = CMSampleBufferGetSampleAttachmentsArray(sampleBuffer, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]],
              let status = info.first?[.status] as? Int, SCFrameStatus(rawValue: status) == .complete,
              let frame = CMSampleBufferGetImageBuffer(sampleBuffer),
              let input, let adaptor, input.isReadyForMoreMediaData
        else { return }
        let time = CMSampleBufferGetPresentationTimeStamp(sampleBuffer)
        if !started {
            writer?.startSession(atSourceTime: time)
            started = true
        }
        if adaptor.append(frame, withPresentationTime: time) {
            lastFrame = frame
            lastTime = time
            frames += 1
        }
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        fail("stream stopped: \(error.localizedDescription); the clip is incomplete")
    }

    func finish() {
        queue.async { [self] in
            if finishing { return }
            finishing = true
            guard let writer, let input, started else { fail("no frame arrived; nothing recorded") }
            let now = CMClockGetTime(CMClockGetHostTimeClock())
            if let lastFrame, let adaptor, input.isReadyForMoreMediaData, now > lastTime {
                adaptor.append(lastFrame, withPresentationTime: now)
            }
            input.markAsFinished()
            writer.finishWriting { [self] in
                guard writer.status == .completed else { fail("writing failed: \(writer.error?.localizedDescription ?? "unknown")") }
                print("wrote \(outputURL.path): \(frames) frames")
                exit(0)
            }
        }
    }
}

// Overlapping captures in one guest break each other, and one of them can end
// early and still look finished. The kernel drops this lock when the process dies.
let lockFD = open("/tmp/macvm-record.lock", O_CREAT | O_RDWR, 0o666)
guard lockFD >= 0 else { fail("cannot open /tmp/macvm-record.lock") }
if flock(lockFD, LOCK_EX | LOCK_NB) != 0 {
    print("another recording is running in this VM; waiting for it")
    fflush(stdout)
    guard flock(lockFD, LOCK_EX) == 0 else { fail("cannot lock /tmp/macvm-record.lock") }
}

_ = CGMainDisplayID()
let recorder = Recorder()
Task {
    do {
        try await recorder.start()
    } catch {
        fail("capture failed to start: \(error.localizedDescription)")
    }
    try await Task.sleep(nanoseconds: UInt64(seconds * 1_000_000_000))
    recorder.finish()
}
dispatchMain()
