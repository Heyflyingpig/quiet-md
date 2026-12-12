package com.s1dashu.quietmd

import android.content.res.AssetFileDescriptor
import android.database.Cursor
import android.database.MatrixCursor
import android.graphics.Point
import android.os.CancellationSignal
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import android.provider.DocumentsContract.Root
import android.provider.DocumentsProvider
import android.webkit.MimeTypeMap
import java.io.File
import java.io.FileNotFoundException

/**
 * 「Quiet」 in the system's Files app and in every app's document picker (Storage Access
 * Framework): the top-level folders as they are on disk (LibraryPlace.documents), browsed, opened,
 * edited, copied in and out, renamed, moved and deleted by other apps as files in a folder are.
 * Hidden entries (`.quiet`, where a folder keeps its history and settings) aren't shown. Quiet
 * notices what another app changed the way it notices any change on disk (src/disk_poll.rs).
 *
 * Document ids are `root` and `root/<path inside it>`; the root supports picking a whole folder
 * (ACTION_OPEN_DOCUMENT_TREE), so an app such as a Markdown editor can keep working in one.
 */
class QuietDocumentsProvider : DocumentsProvider() {
    private val base: File get() = LibraryPlace.documents(context!!)

    private fun fileOf(id: String): File {
        if (id == ROOT) return base
        if (!id.startsWith("$ROOT/")) throw FileNotFoundException(id)
        val rel = id.removePrefix("$ROOT/")
        val f = File(base, rel)
        // never outside the root: `..` and links out of it
        if (rel.split('/').any { it == ".." || it.isEmpty() } || !f.canonicalPath.startsWith(base.canonicalPath)) throw FileNotFoundException(id)
        return f
    }

    private fun idOf(f: File): String = if (f == base) ROOT else "$ROOT/" + f.relativeTo(base).path

    override fun onCreate(): Boolean = true

    override fun queryRoots(projection: Array<out String>?): Cursor {
        val c = MatrixCursor(projection ?: ROOT_COLUMNS)
        val dir = base.apply { mkdirs() }
        c.newRow().apply {
            add(Root.COLUMN_ROOT_ID, ROOT)
            add(Root.COLUMN_DOCUMENT_ID, ROOT)
            add(Root.COLUMN_TITLE, "Quiet")
            add(Root.COLUMN_SUMMARY, null)
            add(Root.COLUMN_ICON, R.mipmap.ic_launcher)
            add(Root.COLUMN_FLAGS, Root.FLAG_SUPPORTS_CREATE or Root.FLAG_SUPPORTS_IS_CHILD or Root.FLAG_SUPPORTS_SEARCH or Root.FLAG_LOCAL_ONLY)
            add(Root.COLUMN_MIME_TYPES, "*/*")
            add(Root.COLUMN_AVAILABLE_BYTES, dir.usableSpace)
        }
        return c
    }

    override fun queryDocument(documentId: String, projection: Array<out String>?): Cursor =
        MatrixCursor(projection ?: DOC_COLUMNS).also { row(it, fileOf(documentId)) }

    override fun queryChildDocuments(parentDocumentId: String, projection: Array<out String>?, sortOrder: String?): Cursor {
        val dir = fileOf(parentDocumentId)
        val c = MatrixCursor(projection ?: DOC_COLUMNS)
        dir.listFiles()?.filter { shown(it) }?.sortedWith(compareBy({ !it.isDirectory }, { it.name.lowercase() }))?.forEach { row(c, it) }
        c.setNotificationUri(context!!.contentResolver, DocumentsContract.buildChildDocumentsUri(AUTHORITY, parentDocumentId))
        return c
    }

    override fun querySearchDocuments(rootId: String, query: String, projection: Array<out String>?): Cursor {
        val c = MatrixCursor(projection ?: DOC_COLUMNS)
        var n = 0
        base.walkTopDown().onEnter { it == base || shown(it) }.filter { it != base && shown(it) && it.name.contains(query, ignoreCase = true) }
            .forEach { if (n++ < 200) row(c, it) }
        return c
    }

    override fun isChildDocument(parentDocumentId: String, documentId: String): Boolean =
        documentId != parentDocumentId && (parentDocumentId == ROOT && documentId.startsWith("$ROOT/") || documentId.startsWith("$parentDocumentId/"))

    override fun getDocumentType(documentId: String): String = typeOf(fileOf(documentId))

    override fun openDocument(documentId: String, mode: String, signal: CancellationSignal?): ParcelFileDescriptor {
        val f = fileOf(documentId)
        val m = ParcelFileDescriptor.parseMode(mode)
        if (!mode.contains('w')) return ParcelFileDescriptor.open(f, m)
        // a write: tell whoever lists the folder when it's done
        return ParcelFileDescriptor.open(f, m, Handler(Looper.getMainLooper())) { changed(f.parentFile) }
    }

    override fun openDocumentThumbnail(documentId: String, sizeHint: Point?, signal: CancellationSignal?): AssetFileDescriptor {
        val f = fileOf(documentId)
        return AssetFileDescriptor(ParcelFileDescriptor.open(f, ParcelFileDescriptor.MODE_READ_ONLY), 0, f.length())
    }

    override fun createDocument(parentDocumentId: String, mimeType: String, displayName: String): String {
        val dir = fileOf(parentDocumentId)
        val f = free(dir, clean(displayName), mimeType == Document.MIME_TYPE_DIR)
        val ok = if (mimeType == Document.MIME_TYPE_DIR) f.mkdirs() else f.createNewFile()
        if (!ok) throw FileNotFoundException("couldn't create ${f.name}")
        changed(dir)
        return idOf(f)
    }

    override fun renameDocument(documentId: String, displayName: String): String {
        val f = fileOf(documentId)
        if (documentId == ROOT) throw UnsupportedOperationException()
        val to = File(f.parentFile, clean(displayName))
        if (to.exists() && !to.name.equals(f.name, ignoreCase = true)) throw IllegalStateException("${to.name} exists")
        if (!f.renameTo(to)) throw IllegalStateException("couldn't rename")
        changed(f.parentFile)
        return idOf(to)
    }

    override fun deleteDocument(documentId: String) {
        if (documentId == ROOT) throw UnsupportedOperationException()
        val f = fileOf(documentId)
        if (!f.deleteRecursively()) throw IllegalStateException("couldn't delete ${f.name}")
        changed(f.parentFile)
    }

    override fun removeDocument(documentId: String, parentDocumentId: String) = deleteDocument(documentId)

    override fun moveDocument(sourceDocumentId: String, sourceParentDocumentId: String, targetParentDocumentId: String): String {
        val f = fileOf(sourceDocumentId)
        val dir = fileOf(targetParentDocumentId)
        val to = free(dir, f.name, f.isDirectory)
        if (!f.renameTo(to)) throw IllegalStateException("couldn't move ${f.name}")
        changed(f.parentFile); changed(dir)
        return idOf(to)
    }

    override fun copyDocument(sourceDocumentId: String, targetParentDocumentId: String): String {
        val f = fileOf(sourceDocumentId)
        val dir = fileOf(targetParentDocumentId)
        val to = free(dir, f.name, f.isDirectory)
        if (!f.copyRecursively(to)) throw IllegalStateException("couldn't copy ${f.name}")
        changed(dir)
        return idOf(to)
    }

    private fun changed(dir: File?) {
        if (dir == null) return
        runCatching { context!!.contentResolver.notifyChange(DocumentsContract.buildChildDocumentsUri(AUTHORITY, idOf(dir)), null) }
    }

    private fun row(c: MatrixCursor, f: File) {
        if (!f.exists()) throw FileNotFoundException(f.name)
        val dir = f.isDirectory
        val type = typeOf(f)
        var flags = Document.FLAG_SUPPORTS_COPY or Document.FLAG_SUPPORTS_MOVE
        if (f != base) flags = flags or Document.FLAG_SUPPORTS_DELETE or Document.FLAG_SUPPORTS_RENAME or Document.FLAG_SUPPORTS_REMOVE
        if (dir) flags = flags or Document.FLAG_DIR_SUPPORTS_CREATE else flags = flags or Document.FLAG_SUPPORTS_WRITE
        if (type.startsWith("image/")) flags = flags or Document.FLAG_SUPPORTS_THUMBNAIL
        c.newRow().apply {
            add(Document.COLUMN_DOCUMENT_ID, idOf(f))
            add(Document.COLUMN_DISPLAY_NAME, if (f == base) "Quiet" else f.name)
            add(Document.COLUMN_MIME_TYPE, type)
            add(Document.COLUMN_SIZE, if (dir) null else f.length())
            add(Document.COLUMN_LAST_MODIFIED, f.lastModified())
            add(Document.COLUMN_FLAGS, flags)
            add(Document.COLUMN_ICON, if (f == base) R.mipmap.ic_launcher else null)
        }
    }

    companion object {
        const val ROOT = "root"
        const val AUTHORITY = "com.s1dashu.quietmd.documents"
        private val ROOT_COLUMNS = arrayOf(Root.COLUMN_ROOT_ID, Root.COLUMN_DOCUMENT_ID, Root.COLUMN_TITLE, Root.COLUMN_SUMMARY, Root.COLUMN_ICON, Root.COLUMN_FLAGS, Root.COLUMN_MIME_TYPES, Root.COLUMN_AVAILABLE_BYTES)
        private val DOC_COLUMNS = arrayOf(Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE, Document.COLUMN_SIZE, Document.COLUMN_LAST_MODIFIED, Document.COLUMN_FLAGS, Document.COLUMN_ICON)

        /** Not `.quiet` and the like: what a folder keeps for itself. */
        fun shown(f: File) = !f.name.startsWith(".")

        fun typeOf(f: File): String = if (f.isDirectory) Document.MIME_TYPE_DIR else when (val ext = f.extension.lowercase()) {
            "md", "markdown" -> "text/markdown"
            "xml" -> "application/xml"
            "excalidraw" -> "application/json"
            "sqlite" -> "application/vnd.sqlite3"
            else -> MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: "application/octet-stream"
        }

        /** What a name can't hold here: a separator, nothing, or `.`/`..`. */
        private fun clean(name: String): String = name.replace('/', '_').replace('\u0000', '_').trim().let { if (it.isEmpty() || it == "." || it == "..") "_" else it }

        /** `name` in `dir`, or `name (2)`… when it is taken (the extension kept). */
        fun free(dir: File, name: String, isDir: Boolean): File {
            val first = File(dir, name)
            if (!first.exists()) return first
            val stem = if (isDir || !name.contains('.') || name.startsWith(".")) name else name.substringBeforeLast('.')
            val ext = if (stem == name) "" else "." + name.substringAfterLast('.')
            return (2..10_000).asSequence().map { File(dir, "$stem ($it)$ext") }.first { !it.exists() }
        }
    }
}
