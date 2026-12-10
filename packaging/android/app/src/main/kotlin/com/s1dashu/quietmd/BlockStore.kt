package com.s1dashu.quietmd

import android.content.Context
import android.net.Uri
import android.os.Looper
import com.google.android.gms.auth.blockstore.Blockstore
import com.google.android.gms.auth.blockstore.RetrieveBytesRequest
import com.google.android.gms.auth.blockstore.StoreBytesData
import com.google.android.gms.tasks.Tasks
import java.security.MessageDigest
import java.util.concurrent.TimeUnit

/**
 * End-to-end encryption's escrow key in Google's Block Store (src/android.rs `BlockStore`, the
 * core's `local::Escrow`; docs/design/cloud-e2ee.md §6.2): a new phone on the same Google account
 * gets it back with nothing asked, as an iPhone does from iCloud Keychain. Kept only where Block
 * Store's cloud copy is end-to-end encrypted (the phone has a screen lock); otherwise the phone
 * goes through another device's 允许. The calls wait (up to 10 s) and come from Rust's background
 * threads; on the main thread a read answers nothing and a write goes on without waiting.
 */
object BlockStore {
    /** One entry per service and account: `quiet_e2ee_<hash of host and account>` (Block Store's keys take letters, digits, `_` and `-`). */
    private fun key(service: String, account: String): String {
        val host = Uri.parse(service).host ?: service
        val h = MessageDigest.getInstance("SHA-256").digest("$host/$account".toByteArray(Charsets.UTF_8))
        return "quiet_e2ee_" + h.take(16).joinToString("") { "%02x".format(it) }
    }

    @Volatile private var e2ee: Boolean? = null

    /** Whether Block Store's cloud copy is end-to-end encrypted (a screen lock is set); asked once it says yes. */
    fun available(ctx: Context): Boolean {
        e2ee?.let { if (it) return true }
        if (Looper.myLooper() == Looper.getMainLooper()) return e2ee ?: false
        val v = runCatching { Tasks.await(Blockstore.getClient(ctx).isEndToEndEncryptionAvailable, 10, TimeUnit.SECONDS) }.getOrDefault(false)
        e2ee = v
        return v
    }

    fun get(ctx: Context, service: String, account: String): String? {
        if (Looper.myLooper() == Looper.getMainLooper()) return null
        return runCatching {
            val k = key(service, account)
            val r = Tasks.await(Blockstore.getClient(ctx).retrieveBytes(RetrieveBytesRequest.Builder().setKeys(listOf(k)).build()), 10, TimeUnit.SECONDS)
            r.blockstoreDataMap[k]?.bytes?.toString(Charsets.UTF_8)
        }.getOrNull()
    }

    fun put(ctx: Context, service: String, account: String, text: String): Boolean {
        val client = Blockstore.getClient(ctx)
        val store = {
            runCatching {
                if (!available(ctx)) false
                else {
                    val data = StoreBytesData.Builder().setKey(key(service, account)).setBytes(text.toByteArray(Charsets.UTF_8)).setShouldBackupToCloud(true).build()
                    Tasks.await(client.storeBytes(data), 10, TimeUnit.SECONDS); true
                }
            }.getOrDefault(false)
        }
        if (Looper.myLooper() == Looper.getMainLooper()) { Thread { store() }.start(); return true }
        return store()
    }
}
