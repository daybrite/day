// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

package dev.daybrite.layoutreference

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp

class Reference : ComponentActivity() {
    private val frames = mutableMapOf<String, LayoutCoordinates>()

    private fun Modifier.record(key: String) = onGloballyPositioned { coordinates ->
        frames[key] = coordinates
        if (frames.size == 8) {
            fun y(name: String) = frames.getValue(name).positionInRoot().y
            fun height(name: String) = frames.getValue(name).size.height.toFloat()
            val metrics = listOf(
                height("first"), y("second") - y("first") - height("first"),
                height("lead"), y("caption") - y("lead"), height("wrap"),
                frames.getValue("span").size.width.toFloat(),
                y("decorated") - y("second") - height("second"), height("capped")
            ).map { it / resources.displayMetrics.density }
            val file = cacheDir.resolve("reference-layout.tmp")
            file.writeText(metrics.toString())
            check(file.renameTo(cacheDir.resolve("reference-layout.json")))
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent {
            // Synthetic text and dimensions shared with layout_metrics.rs.
            MaterialTheme {
                val body = MaterialTheme.typography.bodyLarge
                Column {
                    Text("Ag", Modifier.record("first"), style = body)
                    Text("Ag", Modifier.record("second"), style = body)
                    Text("Ag", Modifier.width(120.dp).record("decorated").padding(horizontal = 4.dp)
                        .background(MaterialTheme.colorScheme.surface), style = body)
                    Row {
                        Text("Ag", Modifier.alignByBaseline().record("lead"), style = body)
                        Text("Ag", Modifier.alignByBaseline().record("caption"),
                             style = MaterialTheme.typography.bodySmall)
                    }
                    Text("Open the next message in the inbox", Modifier.width(216.dp).record("wrap"),
                         style = body)
                    Text("Ag", Modifier.fillMaxWidth().record("span"), style = body)
                    val density = LocalDensity.current
                    val capped = Density(density.density, minOf(density.fontScale, 1f))
                    CompositionLocalProvider(LocalDensity provides capped) {
                        Text("Ag", Modifier.record("capped"), style = body)
                    }
                }
            }
        }
    }
}
