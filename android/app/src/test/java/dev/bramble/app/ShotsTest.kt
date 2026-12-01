package dev.bramble.app

import android.os.Looper
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.performClick
import com.github.takahirom.roborazzi.captureScreenRoboImage
import org.json.JSONObject
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/**
 * Renders every screen from data captured off the live VM
 * (src/test/resources/live.jsonl) so the phone can be checked against
 * the Mac screenshots in docs/design/mac without a device. Requests a screen makes are
 * answered from replies.json, like the server would.
 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = PHONE)
class ShotsTest {
    @get:Rule val rule = createComposeRule()

    private fun res(n: String) = javaClass.classLoader!!.getResource(n).readText()

    @Before fun feed() {
        Link.test = true
        Link.server = "test"
        Link.openRun = null; Link.blocks.clear(); Link.openSession = null
        Nav.web = null; Nav.file = null; Nav.back.clear()
        res("live.jsonl").lines().filter { it.isNotBlank() }.forEach { Link.feed(it) }
        Nav.repo = "/home/herd/work/bramble"
        val replies = JSONObject(res("replies.json"))
        Link.onSend = { s ->
            val req = if (s.startsWith("{")) JSONObject(s) else null
            val kind = req?.keys()?.next() ?: s.trim('"')
            replies.optJSONObject(kind)?.let { r ->
                val rk = r.keys().next()
                val body = JSONObject(r.getJSONObject(rk).toString())
                req?.optJSONObject(kind)?.opt("id")?.let { body.put("id", it) }
                // a diff answers for whatever file was asked
                if (kind == "GitDiff") req!!.getJSONObject(kind).getString("path").let { p -> body.put("path", p); body.optJSONObject("diff")?.put("path", p) }
                android.os.Handler(Looper.getMainLooper()).post { Link.feed(JSONObject().put(rk, body).toString()) }
            }
        }
    }

    @Composable private fun Themed(content: @Composable () -> Unit) =
        MaterialTheme(colorScheme = darkColorScheme(background = H.BG, surface = H.PANEL, primary = H.ACCENT, onSurface = H.FG)) {
            Box(Modifier.fillMaxSize().background(H.BG)) { content() }
        }

    private fun shot(name: String, content: @Composable () -> Unit) {
        rule.setContent { Themed(content) }
        settle()
        captureScreenRoboImage("build/shots/$name.png")
    }

    private fun settle() {
        repeat(3) { shadowOf(Looper.getMainLooper()).idle(); rule.waitForIdle() }
    }

    private fun tab(t: Tab, name: String) { Nav.tab = t; shot(name) { Shell() } }

    @Test fun home() = tab(Tab.Home, "phone-home")
    @Test fun live() = tab(Tab.Live, "phone-live")
    @Test fun files() = tab(Tab.Files, "phone-files")
    @Test fun git() = tab(Tab.Git, "phone-git")
    @Test fun preview() = tab(Tab.Preview, "phone-preview")
    @Test fun client() = tab(Tab.Client, "phone-client")
    @Test fun procs() = tab(Tab.Procs, "phone-procs")
    @Test fun services() = tab(Tab.Services, "phone-services")
    @Test fun logs() = tab(Tab.Logs, "phone-logs")
    @Test fun prs() = tab(Tab.Prs, "phone-prs")
    @Test fun search() = tab(Tab.Search, "phone-search")
    @Test fun pairInfo() = tab(Tab.Pair, "phone-pairinfo")
    @Test fun settings() = tab(Tab.Settings, "phone-settings")
    @Test fun more() { Nav.tab = Tab.Home; shot("phone-more") { Shell(startMore = true) } }

    @Test fun gitDiff() {
        Nav.tab = Tab.Git
        rule.setContent { Themed { Shell() } }
        settle()
        rule.onAllNodesWithText("capture.rs", substring = true)[0].performClick()
        settle()
        captureScreenRoboImage("build/shots/phone-git-diff.png")
    }

    @Test fun tree() = shot("phone-tree") { WorkspaceTree {} }
    @Test fun launch() { WS.launch = "fix the pairing bug"; Nav.tab = Tab.Home; shot("phone-launch") { Shell() }; WS.launch = null }
    @Test fun sessionMenu() { WS.menu = Link.tmux.first(); Nav.tab = Tab.Home; shot("phone-session-menu") { Shell() }; WS.menu = null }
    @Test fun worktreeMenu() {
        WS.menu = JSONObject().put("worktree", "/home/herd/work/.wt/bramble/hello-world-1").put("repo", "/home/herd/work/bramble")
        Nav.tab = Tab.Home; shot("phone-worktree-menu") { Shell() }; WS.menu = null
    }
    @Test fun restore() { WS.restoreAsked = false; WS.restoreOffer = null; Nav.tab = Tab.Home; shot("phone-restore") { Shell() } }
    @Config(qualifiers = TABLET) @Test fun tabletTree() { Nav.tab = Tab.Files; shot("tablet-files") { Shell() } }

    @Test fun file() = shot("phone-file") { FileView("/home/herd/work/bramble/crates/bramble-core/src/lib.rs") {} }

    @Test fun run() {
        Link.openRun = 7
        Link.feed(res("transcript.json"))
        shot("phone-run") { RunScreen() }
    }

    @Test fun pair() {
        Link.server = ""; Link.up = false
        shot("phone-pair") { PairScreen(android.app.Activity()) }
    }

    @Test fun offline() {
        Link.feed("""{"Conn":{"up":false,"err":"timed out"}}""")
        Nav.tab = Tab.Home
        shot("phone-offline") { Shell() }
    }

    @Config(qualifiers = FOLD) @Test fun foldHome() = tab(Tab.Home, "fold-home")
    @Config(qualifiers = TABLET) @Test fun tabletHome() = tab(Tab.Home, "tablet-home")
    @Config(qualifiers = TABLET) @Test fun tabletGit() = tab(Tab.Git, "tablet-git")
    @Config(qualifiers = TABLET) @Test fun tabletLive() = tab(Tab.Live, "tablet-live")
}

const val PHONE = "w411dp-h891dp-port-xxhdpi"
const val FOLD = "w673dp-h841dp-port-xhdpi"
const val TABLET = "w1280dp-h800dp-land-mdpi"
