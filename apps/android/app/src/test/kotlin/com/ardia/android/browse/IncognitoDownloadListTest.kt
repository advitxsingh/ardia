package com.ardia.android.browse

import android.app.Application
import android.content.ContentProvider
import android.content.ContentUris
import android.content.ContentValues
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri
import android.os.ParcelFileDescriptor
import com.ardia.browser.DownloadResponse
import com.ardia.browser.DownloadSource
import com.ardia.browser.PageDownload
import com.ardia.browser.PostedForm
import com.ardia.mobile.DownloadRecord
import com.ardia.mobile.DownloadState
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Semaphore
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.joinAll
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class IncognitoDownloadListTest {
    internal class Media : ContentProvider() {
        private val added = AtomicLong()

        override fun onCreate() = true

        override fun insert(uri: Uri, values: ContentValues?): Uri = ContentUris.withAppendedId(uri, added.incrementAndGet())

        override fun query(uri: Uri, projection: Array<out String>?, selection: String?, selectionArgs: Array<out String>?, sortOrder: String?): Cursor = MatrixCursor(projection ?: emptyArray())

        override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<out String>?) = 1

        override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?) = 1

        override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor =
            ParcelFileDescriptor.open(File.createTempFile("download", null, context!!.cacheDir), ParcelFileDescriptor.MODE_READ_WRITE)

        override fun getType(uri: Uri): String? = null
    }

    private val job = SupervisorJob()
    private val saved = CopyOnWriteArrayList<DownloadRecord>()
    private val downloads: DownloadCenter
    private val listeners: Set<Job>

    init {
        Robolectric.buildContentProvider(Media::class.java).create("media")
        downloads = DownloadCenter(RuntimeEnvironment.getApplication(), { record -> saved += record }, { null }, CoroutineScope(job + Dispatchers.IO))
        listeners = job.children.toSet()
    }

    private fun download(name: String, isPrivate: Boolean) = runBlocking {
        val headers = mapOf("content-length" to listOf("5"), "content-type" to listOf("text/plain"))
        val started = CountDownLatch(1)
        val source = DownloadSource {
            started.await(20, TimeUnit.SECONDS)
            DownloadResponse(200, headers, "hello".byteInputStream())
        }
        val finished = async(start = CoroutineStart.UNDISPATCHED) { downloads.finished.first() }
        assertTrue(downloads.start(PageDownload("blob:https://shop.example/$name", name, "text/plain", 5, null, null, null, isPrivate, source = source)))
        started.countDown()
        withTimeout(30_000) {
            assertEquals(name, finished.await())
            job.children.filter { it !in listeners }.toList().joinAll()
        }
    }

    private fun posted(name: String, bytes: Int = 1, isPrivate: Boolean = false, source: DownloadSource? = null) =
        PageDownload("https://shop.example/$name", name, "text/plain", 5, null, null, null, isPrivate, source = source, form = PostedForm(ByteArray(bytes), "text/plain", "https://shop.example", "https://shop.example/"))

    private fun awaitSaved(state: DownloadState, count: Int): List<DownloadRecord> = runBlocking {
        withTimeout(30_000) {
            while (saved.count { it.state == state } < count) delay(5)
            saved.filter { it.state == state }
        }
    }

    @After
    fun stop() = job.cancel()

    @Test
    fun anIncognitoDownloadNeverReachesTheList() {
        download("secret.txt", isPrivate = true)
        assertEquals(emptyList<DownloadRecord>(), saved.toList())
        download("open.txt", isPrivate = false)
        assertEquals(setOf("open.txt" to DownloadState.RUNNING, "open.txt" to DownloadState.FINISHED), saved.map { it.fileName to it.state }.toSet())
    }

    @Test
    fun retrySendsAFailedFormAgainUntilItSucceedsOrItsRowGoes() {
        val opens = AtomicLong()
        val returned = Semaphore(0)
        val source = DownloadSource {
            returned.tryAcquire(20, TimeUnit.SECONDS)
            if (opens.incrementAndGet() != 2L) throw java.io.IOException("offline")
            DownloadResponse(200, mapOf("content-length" to listOf("5")), "hello".byteInputStream())
        }
        assertTrue(downloads.start(posted("report.txt", source = source)))
        returned.release()
        val failed = awaitSaved(DownloadState.FAILED, 1).single()
        assertTrue(downloads.retry(failed.id))
        returned.release()
        assertFalse(downloads.retry(failed.id))
        assertFalse(downloads.retry(awaitSaved(DownloadState.FINISHED, 1).single().id))
        assertTrue(downloads.start(posted("report.txt", source = source)))
        returned.release()
        val removed = awaitSaved(DownloadState.FAILED, 2).last()
        downloads.forget(listOf(removed.id))
        assertFalse(downloads.retry(removed.id))
        assertEquals(3L, opens.get())
    }

    @Test
    fun keptFormsStayWithinTheirCountAndBytesAndNeverComeFromIncognito() {
        val kept = ResendableDownloads(most = 2, mostBytes = 10)
        val large = posted("large", bytes = 9)
        for (name in listOf("a", "b", "c")) kept.keep(name, posted(name))
        assertEquals(null, kept.take("a"))
        kept.keep("large", large)
        assertEquals(null, kept.take("b"))
        assertSame(large, kept.take("large"))
        kept.keep("c", posted("c", bytes = 2))
        kept.keep("large", large)
        assertEquals(null, kept.take("c"))
        kept.keep("secret", posted("secret", isPrivate = true))
        assertEquals(null, kept.take("secret"))
    }
}
