package com.ardia.android.filtering

import com.ardia.android.core.CoreStore
import com.ardia.android.core.ExpoDatabase
import com.ardia.android.core.ExpoUpgradeReport
import com.ardia.android.testing.MemorySharedPreferences
import com.ardia.mobile.Core
import com.ardia.mobile.CoreConfig
import com.ardia.mobile.CoreException
import com.ardia.mobile.SettingKey
import com.ardia.mobile.StorageCode
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class CoreBlockingStoreTest {
    @get:Rule
    val folder = TemporaryFolder()

    @Test
    fun aHeldValueIsReleasedOnlyOnceTheCoreHasSavedItsReplacement() = runBlocking {
        val group = folder.newFolder("group").absolutePath
        val core = Core.open(CoreConfig(File(folder.root, "core").absolutePath, group, null, 2u, true))
        val scope = CoroutineScope(Dispatchers.Unconfined)
        val store = CoreStore(core, scope, ExpoUpgradeReport(ExpoDatabase.NoExpoData, 0, 0))
        val local = MemorySharedPreferences()
        val key = "filters.myFilters"
        val held = "$key.heldLocally"
        val refused = "x".repeat(1024 * 1024 + 1)
        val accepted = "||ads.example^"

        val unsaved = CoreBlockingStore(store, local, scope) { throw CoreException.Storage(StorageCode.BUSY) }
        unsaved.setString(key, refused)
        assertEquals(refused, local.getString(held, null))
        unsaved.setString(key, accepted)
        assertEquals(accepted, store.text(SettingKey.MY_FILTERS))
        assertEquals(accepted, local.getString(held, null))

        store.setText(SettingKey.MY_FILTERS, "||older.example^")
        val reopened = CoreBlockingStore(store, local, scope)
        assertNull(local.getString(held, null))
        assertEquals(accepted, store.text(SettingKey.MY_FILTERS))
        assertEquals(accepted, reopened.string(key))
        core.shutdown()
    }
}
