package com.s1dashu.quietmd

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ApplicationInfo
import android.content.pm.ShortcutInfo
import android.content.pm.ShortcutManager
import android.graphics.drawable.Icon
import android.net.Uri
import android.net.ConnectivityManager
import android.net.Network
import android.os.Build
import android.os.Bundle
import android.view.inputmethod.EditorInfo
import android.os.CancellationSignal
import android.webkit.MimeTypeMap
import androidx.core.content.FileProvider
import androidx.credentials.CredentialManager
import androidx.credentials.CustomCredential
import androidx.credentials.GetCredentialRequest
import androidx.credentials.GetCredentialResponse
import androidx.credentials.exceptions.GetCredentialCancellationException
import androidx.credentials.exceptions.GetCredentialException
import androidx.credentials.exceptions.NoCredentialException
import com.google.android.libraries.identity.googleid.GetSignInWithGoogleOption
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning
import com.google.android.libraries.identity.googleid.GoogleIdTokenCredential
import org.holool.gpui.GpuiActivity
import java.io.File
import java.util.concurrent.Executors

/**
 * Quiet's Activity: GPUI draws the whole app (vendor/gpui_android's GpuiActivity hosts it); this
 * adds what the Rust side asks the system for (src/android.rs): the device's name, debug launch
 * variables, and Sign in with Google through the system's account sheet (Credential Manager),
 * whose id token goes to Quiet's service as the desktop's does.
 */
class QuietActivity : GpuiActivity() {
    override fun nativeLibraryName() = "quiet_md"

    private val debuggable get() = applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (debuggable) androidx.core.content.ContextCompat.registerReceiver(this, testIme, IntentFilter(TEST_IME), androidx.core.content.ContextCompat.RECEIVER_EXPORTED)
        getSystemService(ConnectivityManager::class.java)?.registerDefaultNetworkCallback(network)
    }

    /** Back online (or onto another network): sync at once rather than at the next retry, which may be minutes away. */
    private val network = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(n: Network) { QuietNative.online(); wake() }
    }

    override fun onDestroy() {
        runCatching { getSystemService(ConnectivityManager::class.java)?.unregisterNetworkCallback(network) }
        if (debuggable) runCatching { unregisterReceiver(testIme) }
        super.onDestroy()
    }

    /**
     * A debug build's stand-in input method for automated tests (docs/testing/android-e2e.md):
     * `adb shell am broadcast -a com.s1dashu.quietmd.TEST_IME --es op compose --es text 你好` calls
     * the focused view's InputConnection as a keyboard would (compose, commit, finish, delete,
     * action), where an emulator has no Chinese input method that works.
     */
    private val testIme = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            val ic = window.decorView.findFocus()?.onCreateInputConnection(EditorInfo()) ?: return
            val text = intent.getStringExtra("text") ?: ""
            when (intent.getStringExtra("op")) {
                "compose" -> ic.setComposingText(text, 1)
                "commit" -> ic.commitText(text, 1)
                "finish" -> ic.finishComposingText()
                "delete" -> ic.deleteSurroundingText(text.toIntOrNull() ?: 1, 0)
                "action" -> ic.performEditorAction(EditorInfo.IME_ACTION_UNSPECIFIED)
            }
        }
    }

    /** "Pixel 9", "Xiaomi 14": what other devices' conflict copies and the device list call this one. */
    fun deviceName(): String {
        val maker = Build.MANUFACTURER.replaceFirstChar { it.uppercase() }
        val model = Build.MODEL
        return if (model.startsWith(maker, ignoreCase = true)) model else "$maker $model"
    }

    /** A debug build's `--es env "KEY=value\n…"` (automated runs: staging and its test sign-in); never a release's. */
    fun launchEnv(): String? = if (debuggable) intent?.getStringExtra("env") else null

    /** 拼写检查 (Spelling.kt): whether the system's spell checker is on, and a paragraph's misspellings. */
    fun spellAvailable(): Boolean = Spelling.available(applicationContext)
    fun spellCheck(text: String): Array<String> = Spelling.check(applicationContext, text)

    /** End-to-end encryption's recovery key in Block Store (BlockStore.kt), for src/android.rs's `BlockStore`. */
    fun escrowGet(service: String, account: String): String? = if (hasPlayServices()) BlockStore.get(applicationContext, service, account) else null
    fun escrowPut(service: String, account: String, text: String): Boolean = hasPlayServices() && BlockStore.put(applicationContext, service, account, text)
    fun escrowAvailable(): Boolean = hasPlayServices() && BlockStore.available(applicationContext)

    fun hasPlayServices(): Boolean = runCatching { packageManager.getPackageInfo("com.google.android.gms", 0); true }.getOrDefault(false)

    private var signIn: CancellationSignal? = null

    /**
     * Opens the system's Google account sheet; the answer comes back through QuietNative.google:
     * the id token, or an error ("cancelled", "unavailable" when there is no Google account
     * provider on this device, e.g. without Google Play services).
     */
    fun googleSignIn(nonce: String) {
        runOnUiThread {
            signIn?.cancel()
            val cancel = CancellationSignal().also { signIn = it }
            val option = GetSignInWithGoogleOption.Builder(BuildConfig.GOOGLE_SERVER_CLIENT_ID).setNonce(nonce).build()
            val request = GetCredentialRequest.Builder().addCredentialOption(option).build()
            CredentialManager.create(this).getCredentialAsync(this, request, cancel, Executors.newSingleThreadExecutor(),
                object : androidx.credentials.CredentialManagerCallback<GetCredentialResponse, GetCredentialException> {
                    override fun onResult(result: GetCredentialResponse) {
                        val c = result.credential
                        if (c is CustomCredential && c.type == GoogleIdTokenCredential.TYPE_GOOGLE_ID_TOKEN_CREDENTIAL) {
                            QuietNative.google(GoogleIdTokenCredential.createFrom(c.data).idToken, null)
                        } else QuietNative.google(null, "unexpected credential ${c.type}")
                        wake()
                    }
                    override fun onError(e: GetCredentialException) {
                        QuietNative.google(null, when (e) {
                            is GetCredentialCancellationException -> "cancelled"
                            is NoCredentialException -> "unavailable"
                            else -> if (e.type.contains("NO_CREDENTIAL") || e.type.contains("PROVIDER_CONFIGURATION")) "unavailable" else (e.message ?: e.type)
                        })
                        wake()
                    }
                })
        }
    }

    /** 分享…: a document (or an export) to the system's share sheet, as iOS's share sheet. */
    override fun openWithSystem(path: String) {
        runOnUiThread {
            runCatching {
                val file = File(path)
                val uri = FileProvider.getUriForFile(this, "$packageName.files", file)
                val type = when (file.extension.lowercase()) {
                    "xml" -> "application/xml"; "md" -> "text/markdown"
                    else -> MimeTypeMap.getSingleton().getMimeTypeFromExtension(file.extension.lowercase()) ?: "application/octet-stream"
                }
                val send = Intent(Intent.ACTION_SEND).setType(type).putExtra(Intent.EXTRA_STREAM, uri)
                    .putExtra(Intent.EXTRA_TITLE, file.name).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                startActivity(Intent.createChooser(send, null))
            }.onFailure { android.util.Log.w("Quiet", "share failed: $it") }
        }
    }

    /**
     * The launcher's long-press items (src/home_shortcuts.rs): type and title, one item per two
     * lines. Each opens this Activity with ACTION_VIEW and the type as its data, which
     * GpuiActivity hands to the app as a link is, at launch or while running.
     */
    fun setHomeShortcuts(items: String) {
        runCatching {
            val lines = items.split('\n')
            val shortcuts = (0 until lines.size / 2).map { i ->
                val (type, title) = lines[2 * i] to lines[2 * i + 1]
                val open = Intent(Intent.ACTION_VIEW, Uri.parse(type), this, QuietActivity::class.java)
                ShortcutInfo.Builder(this, type.substringAfter(':')).setShortLabel(title).setLongLabel(title)
                    .setIcon(Icon.createWithResource(this, R.drawable.ic_shortcut_new)).setIntent(open).build()
            }
            getSystemService(ShortcutManager::class.java)?.dynamicShortcuts = shortcuts
        }.onFailure { android.util.Log.w("Quiet", "shortcuts failed: $it") }
    }

    /**
     * 扫码 (pairing a device for end-to-end encryption): Google's code scanner, its own camera screen
     * with no permission asked. A `quietmd://` code scanned comes back as a link does (onNewIntent),
     * as when the system camera opens one; anything else is let go. The two sentences are the app's,
     * in its language: the scanner still downloading (first use), or failing.
     */
    fun scanQr(downloading: String, failed: String) {
        runOnUiThread {
            val options = GmsBarcodeScannerOptions.Builder().setBarcodeFormats(Barcode.FORMAT_QR_CODE).build()
            GmsBarcodeScanning.getClient(this, options).startScan()
                .addOnSuccessListener { code ->
                    val v = code.rawValue ?: return@addOnSuccessListener
                    if (v.startsWith("quietmd://", ignoreCase = true)) startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(v), this, QuietActivity::class.java))
                }
                .addOnFailureListener {
                    android.util.Log.w("Quiet", "scan failed: $it")
                    // The scanner's screen comes from Google Play services on first use; until it has, say so.
                    val waiting = (it as? com.google.mlkit.common.MlKitException)?.errorCode == com.google.mlkit.common.MlKitException.UNAVAILABLE || it.message?.contains("download", true) == true
                    android.widget.Toast.makeText(this, if (waiting) downloading else failed, android.widget.Toast.LENGTH_LONG).show()
                }
        }
    }

    /** Where the top-level folders are (LibraryPlace), made if missing: src/android.rs makes it the Documents folder. */
    fun documentsDir(): String = LibraryPlace.documents(this).apply { mkdirs() }.absolutePath

    fun cancelGoogleSignIn() { runOnUiThread { signIn?.cancel(); signIn = null } }
}

private const val TEST_IME = "com.s1dashu.quietmd.TEST_IME"

object QuietNative {
    @JvmStatic external fun google(idToken: String?, error: String?)
    @JvmStatic external fun online()
}
