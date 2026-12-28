import Combine
import SwiftUI

@objc(ShareViewController) final class ShareViewController: UIViewController {
  private let model = ShareModel()
  private var watching: AnyCancellable?

  override func viewDidLoad() {
    super.viewDidLoad()
    view.backgroundColor = .systemGroupedBackground
    view.clipsToBounds = true
    let sheet = UIHostingController(rootView: ShareSheet(model: model, cancel: { [weak self] in self?.cancel() }))
    addChild(sheet)
    sheet.view.frame = view.bounds
    sheet.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
    view.addSubview(sheet.view)
    sheet.didMove(toParent: self)
    isModalInPresentation = true
    watching = model.$phase.sink { [weak self] in if case .sent = $0 { self?.finish() } }
    let items = extensionContext?.inputItems.compactMap { $0 as? NSExtensionItem } ?? []
    Task { await model.open(items) }
  }

  private func cancel() {
    model.close { [weak self] in
      self?.extensionContext?.cancelRequest(withError: CocoaError(.userCancelled))
    }
  }

  private func finish() {
    DispatchQueue.main.asyncAfter(deadline: .now() + 0.9) { [weak self] in
      self?.model.close { self?.extensionContext?.completeRequest(returningItems: nil) }
    }
  }
}
