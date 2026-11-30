import SwiftUI
import UniformTypeIdentifiers

/// What chadd answered a "Manage server" call with (D110).
enum AdminEvent {
    case info(network: String, editConfig: Bool, error: String?)
    case config(network: String, text: String?, etag: String?, error: String?)
    case saved(network: String, error: String?)
    case changed(network: String, kind: AdminKind, file: String, deleted: Bool, error: String?)

    var network: String {
        switch self {
        case let .info(n, _, _), let .config(n, _, _, _), let .saved(n, _), let .changed(n, _, _, _, _): n
        }
    }
}

/// One emoji, sticker or clip in the list; `url` is an image's.
private struct AssetRow: Identifiable {
    let shown: String
    let file: String
    let url: String?
    var id: String { file }
}

private enum AdminTab: Hashable {
    case emoji, stickers, sounds, config

    var label: String {
        switch self {
        case .emoji: "Emoji"
        case .stickers: "Stickers"
        case .sounds: "Sounds"
        case .config: "Settings"
        }
    }

    var kind: AdminKind? {
        switch self {
        case .emoji: .emoji
        case .stickers: .sticker
        case .sounds: .sound
        case .config: nil
        }
    }
}

/// "Manage server…" (D110), as on desktop and Android: an admin adds and
/// removes the network's emoji, stickers and soundboard clips, and changes
/// its settings in chadd.toml (D112).
struct AdminView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let net: Network

    /// nil until chadd says whether we're an admin.
    @State private var info: (editConfig: Bool, error: String?)?
    @State private var tab = AdminTab.emoji
    @State private var busy = false
    @State private var error: String?
    /// The picked file: the extension it goes up with, and its bytes.
    @State private var picked: (ext: String, bytes: Data)?
    @State private var name = ""
    @State private var picking = false
    /// Asked before anything is removed: the file whose trash was tapped.
    @State private var confirm: String?
    @State private var config = ConfigState()

    struct ConfigState {
        /// chadd.toml as loaded, its ETag and the settings in it; nil until it's loaded.
        var loaded: (text: String, etag: String, settings: ServerSettings)?
        /// The settings as edited.
        var settings: ServerSettings?
        var loading = false
        var saving = false
        var saved = false
        var confirm = false
        var error: String?
    }

    var body: some View {
        NavigationStack {
            content
                .navigationTitle("Manage \(net.name)")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) { Button("Done") { dismiss() } }
                }
        }
        .onAppear {
            model.adminEvents.removeAll()
            model.client.admin(network: net.network)
            model.client.refreshEmoji(network: net.network)
            model.sounds.openAdmin(network: net.network)
        }
        .onChange(of: model.adminEvents.count) { _, n in
            guard n > 0 else { return }
            let events = model.adminEvents
            model.adminEvents.removeAll()
            for e in events where e.network == net.network { handle(e) }
        }
        .onChange(of: tab) { _, t in
            picked = nil
            name = ""
            error = nil
            if t == .config { loadConfig() }
        }
        .fileImporter(isPresented: $picking, allowedContentTypes: types) { result in
            if case let .success(url) = result { read(url) }
        }
        .confirmationDialog(
            "Remove \(confirm ?? "")?",
            isPresented: Binding(get: { confirm != nil }, set: { if !$0 { confirm = nil } }),
            titleVisibility: .visible
        ) {
            Button("Remove", role: .destructive) {
                if let file = confirm, let kind = tab.kind {
                    busy = true
                    error = nil
                    model.client.adminDelete(network: net.network, kind: kind, file: file)
                }
                confirm = nil
            }
            Button("Keep", role: .cancel) { confirm = nil }
        } message: {
            Text("Everyone on \(net.name) stops seeing it.")
        }
        .alert("Save and restart chadd?", isPresented: $config.confirm) {
            Button("Save and restart") {
                guard let l = config.loaded, let s = config.settings else { return }
                guard let text = applyServerSettings(settings: s, text: l.text) else {
                    config.error = "chadd.toml doesn't parse."
                    return
                }
                config.saving = true
                config.error = nil
                model.client.adminSetConfig(network: net.network, text: text, etag: l.etag)
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("chadd checks it first. Then it restarts, which takes a few seconds. Voice and uploads sign in again by themselves, and IRC stays connected.")
        }
    }

    @ViewBuilder private var content: some View {
        if let info {
            if let e = info.error {
                Text(e).foregroundStyle(.red).padding()
                Spacer()
            } else {
                VStack(spacing: 0) {
                    Picker("Page", selection: $tab) {
                        Text(AdminTab.emoji.label).tag(AdminTab.emoji)
                        Text(AdminTab.stickers.label).tag(AdminTab.stickers)
                        Text(AdminTab.sounds.label).tag(AdminTab.sounds)
                        if info.editConfig { Text(AdminTab.config.label).tag(AdminTab.config) }
                    }
                    .pickerStyle(.segmented)
                    .padding(.horizontal)
                    if let kind = tab.kind {
                        assets(kind)
                    } else {
                        configPage
                    }
                }
            }
        } else {
            HStack {
                ProgressView()
                Text("Checking you're an admin…")
            }
            .padding()
            Spacer()
        }
    }

    private var types: [UTType] {
        guard let kind = tab.kind else { return [] }
        return adminExtensions(kind: kind).compactMap { UTType(filenameExtension: $0) }
    }

    private func handle(_ e: AdminEvent) {
        switch e {
        case let .info(_, editConfig, error):
            info = (editConfig, error)
            if !editConfig && tab == .config { tab = .emoji }
        case let .config(_, text, etag, error):
            config.loading = false
            if let text, let etag, let settings = serverSettings(text: text) {
                config.loaded = (text, etag, settings)
                config.settings = settings
                config.error = nil
            } else if text != nil {
                config.error = "chadd.toml doesn't parse."
            } else {
                config.error = error
            }
        case let .saved(_, error):
            config.saving = false
            if let error {
                config.error = error
            } else {
                config.saved = true
                config.loaded = nil
            }
        case let .changed(_, _, _, deleted, err):
            busy = false
            error = err
            if err == nil && !deleted {
                picked = nil
                name = ""
            }
        }
    }

    private func loadConfig() {
        guard config.loaded == nil, !config.loading, !config.saved else { return }
        config.loading = true
        config.error = nil
        model.client.adminConfig(network: net.network)
    }

    /// The picked file, read whole if it isn't too big.
    private func read(_ url: URL) {
        guard let kind = tab.kind else { return }
        guard let ext = adminExtension(kind: kind, fileName: url.lastPathComponent) else {
            error = "chadd doesn't take that kind of file here."
            return
        }
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        let max = adminMaxBytes(kind: kind)
        let size = (try? url.resourceValues(forKeys: [.fileSizeKey]))?.fileSize ?? 0
        guard UInt64(size) <= max, let data = try? Data(contentsOf: url), UInt64(data.count) <= max else {
            error = "\(url.lastPathComponent) is too big: \(max / 1_000_000) MB at most, or couldn't be read."
            return
        }
        picked = (ext, data)
        name = adminSuggest(kind: kind, stem: url.deletingPathExtension().lastPathComponent)
        error = nil
    }

    /// The Emoji, Stickers or Sounds page: the add form, then what's there.
    private func assets(_ kind: AdminKind) -> some View {
        let _ = (model.tick, model.media.tick)
        let board = model.sounds.admin
        let rows: [AssetRow] = kind == .sound
            ? (board?.clips ?? []).map { AssetRow(shown: $0.name, file: $0.file, url: nil) }
            : model.client.customEmoji(network: net.network)
                .filter { $0.sticker == (kind == .sticker) }
                .map { AssetRow(shown: ":\($0.name):", file: String($0.url.split(separator: "/").last ?? ""), url: $0.url) }
        return List {
            Section {
                Button("Choose a file…") { picking = true }.disabled(busy)
                if let picked {
                    let file = "\(name).\(picked.ext)"
                    let ok = adminFileOk(kind: kind, file: file)
                    HStack {
                        TextField("Name", text: $name)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                            .disabled(busy)
                        Text(".\(picked.ext)").foregroundStyle(.secondary)
                    }
                    if !ok {
                        Text("That name won't do; see the rules below.").font(.footnote).foregroundStyle(.orange)
                    }
                    HStack {
                        Button("Upload") {
                            busy = true
                            error = nil
                            model.client.adminPut(network: net.network, kind: kind, file: file, bytes: picked.bytes)
                        }
                        .disabled(!ok || busy)
                        Spacer()
                        if busy { ProgressView() }
                        Button("Cancel", role: .cancel) {
                            self.picked = nil
                            name = ""
                        }
                        .disabled(busy)
                    }
                    .buttonStyle(.borderless)
                }
                if let error {
                    Text(error).foregroundStyle(.red)
                }
            } footer: {
                Text(adminHint(kind: kind))
            }
            Section {
                if kind == .sound, board?.clips == nil {
                    if let e = board?.error { Text(e).foregroundStyle(.secondary) } else { ProgressView() }
                } else if rows.isEmpty {
                    Text("None yet.").foregroundStyle(.secondary)
                }
                ForEach(rows) { row in
                    let (shown, file) = (row.shown, row.file)
                    HStack {
                        if let url = row.url {
                            let side: CGFloat = kind == .sticker ? 48 : 28
                            if let img = model.media.emojiImage(network: net.network, url: url, height: side) {
                                Image(uiImage: img)
                                    .accessibilityHidden(true)
                            } else {
                                ProgressView().frame(width: side, height: side)
                            }
                        }
                        VStack(alignment: .leading) {
                            Text(shown).lineLimit(1)
                            if kind == .sound { Text(file).font(.caption).foregroundStyle(.secondary) }
                        }
                        Spacer()
                        Button(role: .destructive) { confirm = file } label: {
                            Image(systemName: "trash")
                        }
                        .buttonStyle(.borderless)
                        .disabled(busy)
                        .accessibilityLabel("Remove \(file)")
                    }
                }
            }
        }
    }

    /// The Settings page: the parts of chadd.toml that don't need the
    /// server's filesystem, as a form (D112).
    @ViewBuilder private var configPage: some View {
        if config.saved {
            VStack(alignment: .leading, spacing: 8) {
                Text("Saved. chadd is restarting and will be back in a few seconds.")
                Text("Voice, uploads and the rest sign in to it again by themselves. IRC isn't affected.")
                    .foregroundStyle(.secondary)
                Button("Load them again") {
                    config = ConfigState()
                    loadConfig()
                }
            }
            .padding()
            Spacer()
        } else if let loaded = config.loaded, let s = config.settings {
            let dirty = s != loaded.settings
            let set = { (f: (inout ServerSettings) -> Void) in
                var n = s
                f(&n)
                config.settings = n
            }
            Form {
                Section {
                    TextField("Name", text: Binding(get: { s.name }, set: { v in set { $0.name = v } }))
                    TextField("Icon URL", text: Binding(get: { s.icon }, set: { v in set { $0.icon = v } }))
                        .keyboardType(.URL)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                    TextField("Home channel, like #lobby", text: Binding(get: { s.home }, set: { v in set { $0.home = v } }))
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                } footer: {
                    Text("Leave the icon or home channel empty for none. Every chad is put in the home channel.")
                }
                Section {
                    Picker("Sign-ups", selection: Binding(get: { s.signUps }, set: { v in set { $0.signUps = v } })) {
                        Text("Open").tag(SignUps.open)
                        Text("Closed").tag(SignUps.closed)
                    }
                    Toggle("Offer \"Continue as guest\"", isOn: Binding(get: { s.guests }, set: { v in set { $0.guests = v } }))
                    Toggle("Name the games people play", isOn: Binding(get: { s.discordGames }, set: { v in set { $0.discordGames = v } }))
                } footer: {
                    Text("Guests only work when ergo lets people in without an account. Game names come from Discord's list, an undocumented endpoint that may go away.")
                }
                Section {
                    if let limit = s.uploadMaxBytes {
                        LabeledContent("Upload limit (MiB)") {
                            TextField("MiB", value: Binding(
                                get: { Int(limit >> 20) },
                                set: { v in set { $0.uploadMaxBytes = UInt64(min(max(v, 1), 10_240)) << 20 } }
                            ), format: .number)
                            .keyboardType(.numberPad)
                            .multilineTextAlignment(.trailing)
                        }
                    } else {
                        Text("Uploads are off. They're turned on on the server.").foregroundStyle(.secondary)
                    }
                } footer: {
                    Text("Everything else in chadd.toml is changed on the server.")
                }
                if let e = config.error {
                    Text(e).foregroundStyle(.red)
                }
                Section {
                    Button("Save…") { config.confirm = true }
                        .disabled(!dirty || config.saving)
                    Button("Discard changes") {
                        config.settings = loaded.settings
                        config.error = nil
                    }
                    .disabled(!dirty || config.saving)
                    // Someone else saved meanwhile: with no edits to lose, fetch theirs.
                    Button("Reload") {
                        config = ConfigState()
                        loadConfig()
                    }
                    .disabled(dirty || config.saving)
                    if config.saving { ProgressView() }
                }
            }
            .disabled(config.saving)
        } else if let e = config.error {
            VStack(alignment: .leading, spacing: 8) {
                Text(e).foregroundStyle(.red)
                Button("Try again") {
                    config = ConfigState()
                    loadConfig()
                }
            }
            .padding()
            Spacer()
        } else {
            ProgressView().padding()
            Spacer()
        }
    }
}
