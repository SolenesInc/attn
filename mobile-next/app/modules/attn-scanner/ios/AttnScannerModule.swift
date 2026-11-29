import AVFoundation
import ExpoModulesCore
import UIKit
import VisionKit

public class AttnScannerModule: Module {
  private var scanning: QRScan?

  public func definition() -> ModuleDefinition {
    Name("AttnScanner")

    AsyncFunction("scan") { (promise: Promise) in
      Task { @MainActor in
        guard DataScannerViewController.isSupported else {
          return promise.reject(ScanFailure("this device cannot scan codes with its camera"))
        }
        let granted = await AVCaptureDevice.requestAccess(for: .video)
        guard granted, DataScannerViewController.isAvailable else {
          return promise.reject(ScanFailure("camera access is off; turn it on in Settings → attn"))
        }
        guard let presenter = self.appContext?.utilities?.currentViewController() else {
          return promise.reject(ScanFailure("attn has no screen to show the scanner on"))
        }
        let scan = QRScan { code in
          self.scanning = nil
          promise.resolve(code)
        }
        self.scanning = scan
        scan.present(from: presenter)
      }
    }
  }
}

@MainActor
final class QRScan: NSObject, DataScannerViewControllerDelegate {
  private let scanner = DataScannerViewController(
    recognizedDataTypes: [.barcode(symbologies: [.qr])], qualityLevel: .balanced, isHighlightingEnabled: true)
  private let finished: (String?) -> Void
  private var done = false

  init(finished: @escaping (String?) -> Void) {
    self.finished = finished
    super.init()
    scanner.delegate = self
    scanner.navigationItem.title = "Scan the code in attn → Settings → Phones"
    scanner.navigationItem.leftBarButtonItem = UIBarButtonItem(
      systemItem: .cancel, primaryAction: UIAction { [weak self] _ in self?.finish(nil) })
  }

  func present(from presenter: UIViewController) {
    let navigation = UINavigationController(rootViewController: scanner)
    navigation.modalPresentationStyle = .fullScreen
    presenter.present(navigation, animated: true) { try? self.scanner.startScanning() }
  }

  func dataScanner(_ dataScanner: DataScannerViewController, didAdd addedItems: [RecognizedItem], allItems: [RecognizedItem]) {
    for case let .barcode(barcode) in addedItems {
      if let code = barcode.payloadStringValue { return finish(code) }
    }
  }

  private func finish(_ code: String?) {
    guard !done else { return }
    done = true
    scanner.stopScanning()
    scanner.navigationController?.dismiss(animated: true) { self.finished(code) }
  }
}

final class ScanFailure: Exception {
  private let text: String
  init(_ text: String) {
    self.text = text
    super.init()
  }
  override var reason: String { text }
}
