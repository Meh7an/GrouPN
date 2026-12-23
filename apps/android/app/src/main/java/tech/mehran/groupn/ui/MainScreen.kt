package tech.mehran.groupn.ui

import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationRail
import androidx.compose.material3.NavigationRailItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import tech.mehran.groupn.Strings

/** The four views of the navigation bar (M4.0: Status, Peers, Services, Rules). */
enum class Tab(val label: String, val icon: ImageVector) {
    STATUS(Strings.TAB_STATUS, GroupnIcons.Power),
    PEERS(Strings.TAB_PEERS, GroupnIcons.Peers),
    SERVICES(Strings.TAB_SERVICES, GroupnIcons.Services),
    RULES(Strings.TAB_RULES, GroupnIcons.Rules),
}

/** From this width the bar becomes a rail beside the content (the canvas's large screen). */
private const val RAIL_FROM_DP = 600

fun hasRail(width: Dp): Boolean = width >= RAIL_FROM_DP.dp

/** The tabs beside the content on a large screen. */
@Composable
fun TabRail(tab: Tab, select: (Tab) -> Unit) {
    NavigationRail(Modifier.padding(top = 8.dp)) {
        Tab.entries.forEach { entry ->
            NavigationRailItem(
                selected = entry == tab,
                onClick = { select(entry) },
                icon = { Icon(entry.icon, null) },
                label = { Text(entry.label) },
            )
        }
    }
}

/** A label of the bar, whose quarter of the width bounds it: smaller at the largest fonts, never broken. */
@Composable
private fun BarLabel(text: String) {
    val size = LocalTextStyle.current.fontSize
    Text(text, maxLines = 1, softWrap = false, autoSize = TextAutoSize.StepBased(minFontSize = size / 2, maxFontSize = size))
}

/** A floating button that adds; Material's own `text` slot would hide the label from a screen reader. */
@Composable
fun FloatingAddButton(label: String, add: () -> Unit) {
    ExtendedFloatingActionButton(onClick = add, shape = RoundedCornerShape(20.dp)) {
        Icon(GroupnIcons.Plus, null)
        Spacer(Modifier.width(12.dp))
        Text(label)
    }
}

/**
 * The tabs' frame: the top bar with `title` and `actions`, then the tab's content, with the
 * navigation bar below it on a phone and a rail beside it on a large screen.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MainScreen(
    tab: Tab,
    select: (Tab) -> Unit,
    title: String,
    snackbar: SnackbarHostState,
    actions: @Composable RowScope.() -> Unit = {},
    floating: @Composable () -> Unit = {},
    content: @Composable () -> Unit,
) {
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val rail = hasRail(maxWidth)
        Row(Modifier.fillMaxSize()) {
            if (rail) TabRail(tab, select)
            Scaffold(
                topBar = { TopAppBar(title = { Text(title, Modifier.semantics { heading() }) }, actions = actions) },
                bottomBar = {
                    if (!rail) {
                        NavigationBar {
                            Tab.entries.forEach { entry ->
                                NavigationBarItem(
                                    selected = entry == tab,
                                    onClick = { select(entry) },
                                    icon = { Icon(entry.icon, null) },
                                    label = { BarLabel(entry.label) },
                                )
                            }
                        }
                    }
                },
                floatingActionButton = floating,
                snackbarHost = { SnackbarHost(snackbar) },
                modifier = Modifier.weight(1f),
            ) { padding ->
                Column(Modifier.fillMaxSize().padding(padding)) { content() }
            }
        }
    }
}
