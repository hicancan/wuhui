package top.hicancan.wuhui

import android.content.Context
import android.util.AtomicFile
import java.io.File
import java.security.MessageDigest
import java.util.UUID
import java.util.concurrent.Executors
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.withContext

/** A shelf entry is the portable file itself. Only practice has a live seat. */
class Library(context: Context, private val failed: () -> Unit) : AutoCloseable {
    private val home = context.filesDir
    private val directory = File(home, "games")
    private val live = File(home, "practice.games")
    private val queue = Executors.newSingleThreadExecutor()
    private val dispatcher = queue.asCoroutineDispatcher()

    fun file(id: String = UUID.randomUUID().toString()) = File(directory, "$id.games")

    fun snapshot(bytes: ByteArray) =
        file(MessageDigest.getInstance("SHA-256").digest(bytes).toHexString())

    fun resume(): ByteArray? = if (live.exists()) AtomicFile(live).readFully() else null

    fun practice(bytes: ByteArray) = write(live, bytes)

    suspend fun books(): List<File> =
        withContext(dispatcher) {
            directory
                .listFiles()
                .orEmpty()
                .filter { it.extension == "games" }
                .sortedByDescending { it.lastModified() }
        }

    // Order the read after every earlier save, even on a fast reopen.
    suspend fun read(file: File, source: ByteArray?): ByteArray =
        withContext(dispatcher) {
            val stored = AtomicFile(file)
            if (source != null && !file.exists()) source else stored.readFully()
        }

    fun remove(file: File) = queue.execute { AtomicFile(file).delete() }

    fun write(file: File, bytes: ByteArray, keepNotes: Boolean = false) =
        queue.execute { if (!keepNotes || !file.exists()) save(file, bytes) }

    // A series must finish recording this game before handing the clock to the next pair of seats.
    suspend fun archive(file: File, bytes: ByteArray) = withContext(dispatcher) { save(file, bytes) }

    private fun save(file: File, bytes: ByteArray) {
        val target = AtomicFile(file)
        try {
            val out = target.startWrite()
            try {
                out.write(bytes)
                target.finishWrite(out)
            } catch (e: Exception) {
                target.failWrite(out)
                throw e
            }
        } catch (_: Exception) {
            failed()
        }
    }

    override fun close() {
        dispatcher.close()
    }
}
