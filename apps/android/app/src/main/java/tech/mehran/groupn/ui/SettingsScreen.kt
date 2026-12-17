package tech.mehran.groupn.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import tech.mehran.groupn.Strings

/** Android's own always-on and lockdown settings, as the service last read them. */
data class AlwaysOn(val alwaysOn: Boolean, val lockdown: Boolean)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsScreen(alwaysOn: AlwaysOn?, back: () -> Unit, openVpnSettings: () -> Unit) {
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(Strings.SETTINGS) },
                navigationIcon = { IconButton(back) { Icon(GroupnIcons.Back, null) } },
            )
        },
    ) { padding ->
        Column(Modifier.fillMaxSize().padding(padding).padding(horizontal = 16.dp)) {
            Text(
                Strings.KEEP_GROUPN_ON,
                Modifier.padding(start = 8.dp, top = 8.dp, bottom = 8.dp),
                style = MaterialTheme.typography.titleSmall,
                color = MaterialTheme.colorScheme.primary,
            )
            if (alwaysOn == null) {
                SettingRow(Strings.ALWAYS_ON_UNKNOWN, null, RoundedCornerShape(24.dp, 24.dp, 8.dp, 8.dp))
            } else {
                SettingRow(
                    if (alwaysOn.alwaysOn) Strings.ALWAYS_ON_ON else Strings.ALWAYS_ON_OFF,
                    Strings.ALWAYS_ON_BODY,
                    RoundedCornerShape(24.dp, 24.dp, 8.dp, 8.dp),
                )
                Spacer(Modifier.height(2.dp))
                SettingRow(
                    if (alwaysOn.lockdown) Strings.LOCKDOWN_ON else Strings.LOCKDOWN_OFF,
                    Strings.LOCKDOWN_BODY,
                    RoundedCornerShape(8.dp),
                )
            }
            Spacer(Modifier.height(2.dp))
            Surface(
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                shape = RoundedCornerShape(8.dp, 8.dp, 24.dp, 24.dp),
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 64.dp)
                    .clickable(role = Role.Button, onClick = openVpnSettings),
            ) {
                Row(
                    Modifier.padding(horizontal = 20.dp, vertical = 20.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        Strings.CHANGE_IN_VPN_SETTINGS,
                        Modifier.weight(1f),
                        color = MaterialTheme.colorScheme.primary,
                        fontWeight = FontWeight.SemiBold,
                    )
                    Icon(GroupnIcons.External, null, Modifier.size(18.dp), tint = MaterialTheme.colorScheme.primary)
                }
            }
        }
    }
}

@Composable
private fun SettingRow(title: String, body: String?, shape: RoundedCornerShape) {
    Surface(color = MaterialTheme.colorScheme.surfaceContainerLow, shape = shape, modifier = Modifier.fillMaxWidth()) {
        Column(Modifier.padding(horizontal = 20.dp, vertical = 16.dp)) {
            Text(title, style = MaterialTheme.typography.bodyLarge)
            body?.let { Text(it, color = MaterialTheme.colorScheme.onSurfaceVariant) }
        }
    }
}

/** The canvas's permission sheets: why, then Android's own dialog. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun PermissionSheet(sheet: Sheet, accept: () -> Unit, decline: () -> Unit) {
    val (title, body, yes, no) = when (sheet) {
        Sheet.LOCAL_NETWORK -> listOf(Strings.LOCAL_NETWORK_TITLE, Strings.LOCAL_NETWORK_BODY, Strings.CONTINUE, Strings.CONNECT_WITHOUT_IT)
        Sheet.NOTIFICATIONS -> listOf(Strings.NOTIFICATIONS_TITLE, Strings.NOTIFICATIONS_BODY, Strings.ALLOW_NOTIFICATIONS, Strings.NOT_NOW)
    }
    ModalBottomSheet(onDismissRequest = decline) {
        Column(Modifier.padding(start = 24.dp, end = 24.dp, bottom = 24.dp)) {
            Text(title, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold)
            Text(body, Modifier.padding(top = 12.dp), style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Spacer(Modifier.height(20.dp))
            BigButton(yes, accept)
            TextButton(decline, Modifier.fillMaxWidth().height(48.dp)) { Text(no) }
        }
    }
}
