package party.gentoo.irchad

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.PrimaryTabRow
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import party.gentoo.irchad.core.AdminKind
import party.gentoo.irchad.core.Network
import party.gentoo.irchad.core.adminExtension
import party.gentoo.irchad.core.adminFileOk
import party.gentoo.irchad.core.adminHint
import party.gentoo.irchad.core.adminMaxBytes
import party.gentoo.irchad.core.adminSuggest

/** What chadd answered a "Manage server" call with (D110). */
sealed class AdminEvent {
    abstract val network: String

    data class Info(override val network: String, val editConfig: Boolean, val error: String?) : AdminEvent()
    data class Config(override val network: String, val text: String?, val etag: String?, val error: String?) :
        AdminEvent()
    data class Saved(override val network: String, val error: String?) : AdminEvent()
    data class Changed(
        override val network: String,
        val kind: AdminKind,
        val file: String,
        val deleted: Boolean,
        val error: String?,
    ) : AdminEvent()
}

private enum class AdminTab(val label: String, val kind: AdminKind?) {
    EMOJI("Emoji", AdminKind.EMOJI),
    STICKERS("Stickers", AdminKind.STICKER),
    SOUNDS("Sounds", AdminKind.SOUND),
    CONFIG("chadd.toml", null),
}

/** A file picked to upload: the extension it goes up with, and its bytes. */
private class Picked(val ext: String, val bytes: ByteArray)

/** chadd.toml as loaded: the text and the ETag to save it with. */
private class Loaded(val text: String, val etag: String)

/**
 * "Manage server…" (D110), as on desktop: an admin adds and removes the
 * network's emoji, stickers and soundboard clips, and edits chadd.toml.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AdminScreen(app: IrChad, net: Network, onDismiss: () -> Unit) {
    // null until chadd says whether we're an admin; then (editConfig, error).
    var info by remember { mutableStateOf<Pair<Boolean, String?>?>(null) }
    var tab by remember { mutableStateOf(AdminTab.EMOJI) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var picked by remember { mutableStateOf<Picked?>(null) }
    var name by remember { mutableStateOf("") }
    var loaded by remember { mutableStateOf<Loaded?>(null) }
    var text by remember { mutableStateOf("") }
    var configError by remember { mutableStateOf<String?>(null) }
    var saving by remember { mutableStateOf(false) }
    var saved by remember { mutableStateOf(false) }
    var confirmSave by remember { mutableStateOf(false) }
    var loading by remember { mutableStateOf(false) }

    LaunchedEffect(net.network) {
        app.client.admin(net.network)
        app.client.refreshEmoji(net.network)
        app.sounds.openAdmin(net.network)
        app.adminEvents.collect { e ->
            if (e.network != net.network) return@collect
            when (e) {
                is AdminEvent.Info -> {
                    info = e.editConfig to e.error
                    if (!e.editConfig && tab == AdminTab.CONFIG) tab = AdminTab.EMOJI
                }
                is AdminEvent.Config -> {
                    loading = false
                    if (e.text != null && e.etag != null) {
                        loaded = Loaded(e.text, e.etag)
                        text = e.text
                        configError = null
                    } else {
                        configError = e.error
                    }
                }
                is AdminEvent.Saved -> {
                    saving = false
                    if (e.error == null) {
                        saved = true
                        loaded = null
                    } else {
                        configError = e.error
                    }
                }
                is AdminEvent.Changed -> {
                    busy = false
                    error = e.error
                    if (e.error == null && !e.deleted) {
                        picked = null
                        name = ""
                    }
                }
            }
        }
    }

    // The config tab loads the file when it's shown and there's none yet.
    val wantConfig = tab == AdminTab.CONFIG && loaded == null && configError == null && !saved
    LaunchedEffect(wantConfig) {
        if (wantConfig && !loading) {
            loading = true
            app.client.adminConfig(net.network)
        }
    }

    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Scaffold(
            topBar = {
                TopAppBar(
                    title = { Text("Manage ${net.name}", maxLines = 1, overflow = TextOverflow.Ellipsis) },
                    navigationIcon = {
                        IconButton(onClick = onDismiss) { Icon(Icons.Default.Close, contentDescription = "Close") }
                    },
                )
            },
        ) { pad ->
            Column(Modifier.padding(pad).fillMaxSize()) {
                val i = info
                when {
                    i == null -> Row(Modifier.padding(16.dp), verticalAlignment = Alignment.CenterVertically) {
                        CircularProgressIndicator(Modifier.size(20.dp))
                        Spacer(Modifier.width(12.dp))
                        Text("Checking you're an admin…")
                    }
                    i.second != null -> Text(
                        i.second!!,
                        Modifier.padding(16.dp),
                        color = MaterialTheme.colorScheme.error,
                    )
                    else -> {
                        val tabs = AdminTab.entries.filter { it != AdminTab.CONFIG || i.first }
                        PrimaryTabRow(selectedTabIndex = tabs.indexOf(tab).coerceAtLeast(0)) {
                            for (t in tabs) {
                                Tab(
                                    selected = t == tab,
                                    onClick = {
                                        if (t != tab) {
                                            tab = t
                                            picked = null
                                            name = ""
                                            error = null
                                        }
                                    },
                                    text = { Text(t.label, maxLines = 1) },
                                )
                            }
                        }
                        val kind = tab.kind
                        if (kind != null) {
                            AssetsPage(
                                app, net, kind, busy, error, picked, name,
                                onName = { name = it },
                                onPicked = { p, suggested ->
                                    picked = p
                                    name = suggested
                                    error = null
                                },
                                onError = { error = it },
                                onCancel = {
                                    picked = null
                                    name = ""
                                },
                                onUpload = { file, bytes ->
                                    busy = true
                                    error = null
                                    app.client.adminPut(net.network, kind, file, bytes)
                                },
                                onDelete = { file ->
                                    busy = true
                                    error = null
                                    app.client.adminDelete(net.network, kind, file)
                                },
                            )
                        } else {
                            ConfigPage(
                                loaded, text, configError, saving, saved,
                                onText = { text = it },
                                onSave = { confirmSave = true },
                                onDiscard = {
                                    loaded?.let { text = it.text }
                                    configError = null
                                },
                                onReload = {
                                    loaded = null
                                    saved = false
                                    configError = null
                                },
                            )
                        }
                    }
                }
            }
        }
    }

    if (confirmSave) {
        AlertDialog(
            onDismissRequest = { confirmSave = false },
            title = { Text("Restart chadd with this config?") },
            text = {
                Text(
                    "chadd checks it first. Then it restarts, which takes a few seconds. " +
                        "Voice and uploads sign in again by themselves, and IRC stays connected.",
                )
            },
            confirmButton = {
                Button(onClick = {
                    confirmSave = false
                    val l = loaded ?: return@Button
                    saving = true
                    configError = null
                    app.client.adminSetConfig(net.network, text, l.etag)
                }) { Text("Save and restart") }
            },
            dismissButton = { TextButton(onClick = { confirmSave = false }) { Text("Cancel") } },
        )
    }
}

/** The Emoji, Stickers or Sounds tab: the add form, then what's there. */
@Composable
private fun AssetsPage(
    app: IrChad,
    net: Network,
    kind: AdminKind,
    busy: Boolean,
    error: String?,
    picked: Picked?,
    name: String,
    onName: (String) -> Unit,
    onPicked: (Picked, String) -> Unit,
    onError: (String) -> Unit,
    onCancel: () -> Unit,
    onUpload: (String, ByteArray) -> Unit,
    onDelete: (String) -> Unit,
) {
    val ctx = androidx.compose.ui.platform.LocalContext.current
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.GetContent()) { uri ->
        if (uri != null) scope.launch {
            when (val r = readPicked(ctx, kind, uri)) {
                is PickResult.Ok -> onPicked(r.picked, r.suggested)
                is PickResult.Bad -> onError(r.error)
            }
        }
    }
    val tick by app.version.collectAsState()
    val board by app.sounds.admin.collectAsState()
    // Asked before anything is removed: the file whose trash was tapped.
    var confirm by remember { mutableStateOf<String?>(null) }

    Column(Modifier.padding(16.dp).fillMaxSize(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Hint(adminHint(kind))
        OutlinedButton(
            enabled = !busy,
            onClick = { pick.launch(if (kind == AdminKind.SOUND) "audio/*" else "image/*") },
        ) { Text("Choose a file…") }
        if (picked != null) {
            val file = "$name.${picked.ext}"
            val ok = adminFileOk(kind, file)
            OutlinedTextField(
                name, onName,
                label = { Text("Name") },
                suffix = { Text(".${picked.ext}") },
                singleLine = true,
                enabled = !busy,
                isError = !ok,
                supportingText = (if (ok) null else "That name won't do; see the rules above.")
                    ?.let { m -> { Text(m) } },
                modifier = Modifier.fillMaxWidth(),
            )
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                Button(enabled = ok && !busy, onClick = { onUpload(file, picked.bytes) }) { Text("Upload") }
                TextButton(enabled = !busy, onClick = onCancel) { Text("Cancel") }
                if (busy) CircularProgressIndicator(Modifier.size(20.dp))
            }
        }
        error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        HorizontalDivider()

        // (shown name, file, emoji url or null)
        val rows: List<Triple<String, String, String?>> = remember(tick, board, kind) {
            when (kind) {
                AdminKind.SOUND -> board?.clips.orEmpty().map { Triple(it.name, it.file, null) }
                else -> app.client.customEmoji(net.network)
                    .filter { it.sticker == (kind == AdminKind.STICKER) }
                    .map { Triple(":${it.name}:", it.url.substringAfterLast('/'), it.url) }
            }
        }
        if (kind == AdminKind.SOUND && board?.clips == null && board?.error == null) {
            CircularProgressIndicator(Modifier.size(20.dp))
        }
        board?.error?.takeIf { kind == AdminKind.SOUND }?.let { Hint(it) }
        if (rows.isEmpty() && (kind != AdminKind.SOUND || board?.clips != null)) Hint("None yet.")
        LazyColumn(Modifier.fillMaxWidth()) {
            items(rows, key = { it.second }) { (shown, file, url) ->
                Row(Modifier.fillMaxWidth().padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                    if (url != null) {
                        val side = if (kind == AdminKind.STICKER) 48.dp else 32.dp
                        Box(Modifier.size(side)) { EmojiImage(app, net.network, url, shown, Modifier.size(side), side) }
                        Spacer(Modifier.width(12.dp))
                    }
                    Column(Modifier.weight(1f)) {
                        Text(shown, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        if (kind == AdminKind.SOUND) Hint(file)
                    }
                    IconButton(enabled = !busy, onClick = { confirm = file }) {
                        Icon(Icons.Default.Delete, contentDescription = "Remove $file")
                    }
                }
            }
        }
    }

    confirm?.let { file ->
        AlertDialog(
            onDismissRequest = { confirm = null },
            title = { Text("Remove $file?") },
            text = { Text("Everyone on ${net.name} stops seeing it.") },
            confirmButton = {
                TextButton(onClick = {
                    confirm = null
                    onDelete(file)
                }) { Text("Remove", color = MaterialTheme.colorScheme.error) }
            },
            dismissButton = { TextButton(onClick = { confirm = null }) { Text("Keep") } },
        )
    }
}

/** The chadd.toml tab: the file as the server has it, to edit and save. */
@Composable
private fun ConfigPage(
    loaded: Loaded?,
    text: String,
    error: String?,
    saving: Boolean,
    saved: Boolean,
    onText: (String) -> Unit,
    onSave: () -> Unit,
    onDiscard: () -> Unit,
    onReload: () -> Unit,
) {
    Column(Modifier.padding(16.dp).fillMaxSize(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (saved) {
            Text("Saved. chadd is restarting and will be back in a few seconds.")
            Hint("Voice, uploads and the rest sign in to it again by themselves. IRC isn't affected.")
            TextButton(onClick = onReload) { Text("Load it again") }
            return@Column
        }
        Hint(
            "chadd.toml on the server. Saving checks it the way chadd's startup does, then restarts chadd. " +
                "Secrets show as \"<unchanged>\": leave that to keep one, or type a new one. " +
                "Addresses and folders can only be changed on the server.",
        )
        if (loaded == null) {
            if (error == null) CircularProgressIndicator(Modifier.size(20.dp))
            else {
                Text(error, color = MaterialTheme.colorScheme.error)
                TextButton(onClick = onReload) { Text("Try again") }
            }
            return@Column
        }
        val dirty = text != loaded.text
        OutlinedTextField(
            text, onText,
            enabled = !saving,
            textStyle = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
            modifier = Modifier.fillMaxWidth().weight(1f),
        )
        error?.let {
            Text(
                it,
                Modifier.verticalScroll(rememberScrollState()),
                color = MaterialTheme.colorScheme.error,
                fontFamily = FontFamily.Monospace,
                style = MaterialTheme.typography.bodySmall,
            )
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            Button(enabled = dirty && !saving, onClick = onSave) { Text("Save…") }
            TextButton(enabled = dirty && !saving, onClick = onDiscard) { Text("Discard") }
            // Someone else saved meanwhile: with no edits to lose, fetch theirs.
            TextButton(enabled = !dirty && !saving, onClick = onReload) { Text("Reload") }
            if (saving) CircularProgressIndicator(Modifier.size(20.dp))
        }
    }
}

private sealed class PickResult {
    class Ok(val picked: Picked, val suggested: String) : PickResult()
    class Bad(val error: String) : PickResult()
}

/** The picked file's bytes and a name for it, read off the main thread. */
private suspend fun readPicked(ctx: Context, kind: AdminKind, uri: Uri): PickResult = withContext(Dispatchers.IO) {
    val resolver = ctx.applicationContext.contentResolver
    val fileName = runCatching {
        resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
            if (it.moveToFirst()) it.getString(0) else null
        }
    }.getOrNull()?.takeIf { it.isNotBlank() } ?: uri.lastPathSegment ?: "file"
    val ext = adminExtension(kind, fileName)
        ?: return@withContext PickResult.Bad("chadd doesn't take that kind of file here.")
    val max = adminMaxBytes(kind)
    val bytes = runCatching {
        val s = resolver.openInputStream(uri) ?: throw java.io.IOException("no stream")
        s.use { readAtMost(it, max.toInt()) }
    }
    val b = bytes.getOrNull()
    when {
        bytes.isFailure -> PickResult.Bad("Couldn't read $fileName.")
        b == null -> PickResult.Bad("$fileName is too big: ${max / 1_000_000u} MB at most.")
        else -> PickResult.Ok(Picked(ext, b), adminSuggest(kind, fileName.substringBeforeLast('.')))
    }
}
