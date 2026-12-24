package tech.mehran.groupn.update

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import tech.mehran.groupn.Strings
import tech.mehran.groupn.ui.ActionRow
import tech.mehran.groupn.ui.AskSheet
import tech.mehran.groupn.ui.SettingRow
import tech.mehran.groupn.ui.groupShape

/** Settings' Updates: the switch, how updates stand, and the one thing to do about it. */
@Composable
fun UpdatesSection(
    look: UpdateLook,
    automatic: Boolean,
    automaticBody: String,
    setAutomatic: (Boolean) -> Unit,
    act: (UpdateAction) -> Unit,
) {
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Surface(color = MaterialTheme.colorScheme.surfaceContainerLow, shape = groupShape(0, 3), modifier = Modifier.fillMaxWidth()) {
            Row(
                Modifier
                    .toggleable(automatic, role = Role.Switch, onValueChange = setAutomatic)
                    .padding(horizontal = 20.dp, vertical = 12.dp)
                    .heightIn(min = 48.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(Modifier.weight(1f)) {
                    Text(UpdateStrings.AUTOMATIC, style = MaterialTheme.typography.bodyLarge)
                    Text(automaticBody, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                Spacer(Modifier.width(16.dp))
                Switch(automatic, null)
            }
        }
        SettingRow(look.title, look.body, groupShape(1, 3), Modifier.semantics(mergeDescendants = true) {}) {
            // The line above says the same in megabytes.
            look.progress?.let { progress ->
                LinearProgressIndicator(
                    { progress },
                    Modifier.fillMaxWidth().padding(top = 8.dp).clearAndSetSemantics {},
                )
            }
        }
        ActionRow(look.action.label, { act(look.action) }, enabled = look.enabled)
    }
}

/** Why GrouPN wants to install apps, before Android's own page for it. */
@Composable
fun AllowSheet(accept: () -> Unit, decline: () -> Unit) = AskSheet(
    UpdateStrings.SHEET_TITLE,
    UpdateStrings.SHEET_BODY,
    UpdateStrings.OPEN_ANDROID_SETTINGS,
    Strings.NOT_NOW,
    accept,
    decline,
)
