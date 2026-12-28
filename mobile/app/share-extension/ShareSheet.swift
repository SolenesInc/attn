import SwiftUI

struct ShareSheet: View {
  @ObservedObject var model: ShareModel
  let cancel: () -> Void

  var body: some View {
    NavigationStack {
      Group {
        if case .sent(let name) = model.phase {
          ContentUnavailableView("Sent to \(name)", systemImage: "checkmark.circle.fill")
        } else if let blocked = model.blocked {
          ContentUnavailableView(blocked, systemImage: "exclamationmark.triangle")
        } else {
          form
        }
      }
      .navigationTitle("Send with attn")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        if !isSent {
          ToolbarItem(placement: .cancellationAction) { Button("Cancel", action: cancel) }
          ToolbarItem(placement: .confirmationAction) {
            Button(isRetry ? "Try again" : "Send", action: model.send).disabled(!model.canSend)
          }
        }
      }
    }
  }

  private var isSent: Bool { if case .sent = model.phase { true } else { false } }
  private var isRetry: Bool { if case .failed = model.phase { true } else { false } }

  private var form: some View {
    List {
      status
      Section { content }
      Section("Send to") { agents }.disabled(model.isLocked)
    }
    .searchable(text: $model.search, prompt: "Find an agent")
  }

  @ViewBuilder private var status: some View {
    switch model.phase {
    case .sending(let part): Section { ProgressView(value: part) { Text("Sending…") } }
    case .failed(let message): Section { Label(message, systemImage: "exclamationmark.triangle.fill") }
    default: EmptyView()
    }
  }

  @ViewBuilder private var content: some View {
    if let shared = model.shared {
      TextField("Add a note", text: $model.note, axis: .vertical).lineLimit(1...5).disabled(model.isLocked)
      ForEach(shared.files) { SharedFileRow(file: $0) }
      if !shared.text.isEmpty { Text(shared.text).lineLimit(4).foregroundStyle(.secondary) }
      ForEach(shared.refused, id: \.self) { Label($0, systemImage: "exclamationmark.triangle") }
      if !model.hasContent && shared.refused.isEmpty { Text("There is nothing here that attn can send.") }
    } else {
      ProgressView("Reading what you shared…")
    }
  }

  @ViewBuilder private var agents: some View {
    ForEach(model.agents) { agent in
      Button { model.chosen = agent.id } label: {
        HStack {
          VStack(alignment: .leading) {
            Text(agent.name).foregroundStyle(.primary)
            Text(agent.detail).font(.footnote).foregroundStyle(.secondary)
          }
          Spacer()
          if model.chosen == agent.id { Image(systemName: "checkmark").foregroundStyle(.tint) }
        }
        .contentShape(Rectangle())
      }
      .buttonStyle(.plain)
      .accessibilityAddTraits(model.chosen == agent.id ? .isSelected : [])
    }
    if model.isConnecting { ProgressView("Connecting…") }
    ForEach(model.troubles, id: \.self) { Label($0, systemImage: "wifi.slash").foregroundStyle(.secondary) }
    if model.view.agents.isEmpty && !model.troubles.isEmpty {
      Text("Nothing was sent. Your agents show here once attn reaches them, or you can share again later.")
        .foregroundStyle(.secondary)
    } else if model.agents.isEmpty && !model.isConnecting {
      Text(model.search.isEmpty ? "No agent is open." : "No agent has this name.")
    }
  }
}

struct SharedFileRow: View {
  let file: SharedFile
  @State private var picture: Image?

  var body: some View {
    HStack {
      if let picture {
        picture.resizable().scaledToFill().frame(width: 44, height: 44)
          .clipShape(RoundedRectangle(cornerRadius: 6))
      } else {
        Image(systemName: "doc").frame(width: 44, height: 44)
      }
      VStack(alignment: .leading) {
        Text(file.name).lineLimit(1).truncationMode(.middle)
        Text(Int64(file.size), format: .byteCount(style: .file)).font(.footnote).foregroundStyle(.secondary)
      }
    }
    .task { 
      picture = SharedItems.picture(file.url, atMost: 512).map { image, orientation in
        Image(decorative: image, scale: 1, orientation: Image.Orientation(orientation))
      }
     }
  }
}

extension Image.Orientation {
  fileprivate init(_ orientation: CGImagePropertyOrientation) {
    self =
      switch orientation {
      case .up: .up
      case .upMirrored: .upMirrored
      case .down: .down
      case .downMirrored: .downMirrored
      case .left: .left
      case .leftMirrored: .leftMirrored
      case .right: .right
      case .rightMirrored: .rightMirrored
      }
  }
}
