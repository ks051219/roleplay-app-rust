package com.dragon.roleplay.ui

import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavHostController
import androidx.navigation.NavType
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.rememberNavController
import androidx.navigation.navArgument

/** 页面转场轻量化参数：缩短时长并缩小横向位移，保持原有方向与登录页 fade 行为。 */
private const val NAV_ENTER_MS = 180
private const val NAV_EXIT_MS = 160

object Routes {
    const val LOGIN = "login"
    const val CHARACTERS = "characters"
    const val ROLES = "roles"
    const val NEW_CHARACTER = "new_character"
    const val IMPORT_TAVERN_CARD = "import_tavern_card"
    const val GROUP_NEW = "group/new"
    const val GROUP_CHAT = "group/{gid}"
    const val CHAT = "chat/{cid}?msg={msg}&chat={chat}"
    const val STAGE_CHAT = "stage-chat/{cid}/{sid}?msg={msg}"
    const val OPENINGS = "openings/{cid}"
    const val EXAMPLES = "examples/{cid}"
    const val GROWTH = "growth/{cid}"
    const val GROWTH_GOALS = "growth-goals/{cid}"
    const val GROWTH_EVENTS = "growth-events/{cid}"
    const val GROWTH_CHECKUP = "growth-checkup/{cid}"
    const val STATE_VARS = "state-vars/{cid}"
    const val LIFE = "life/{cid}"
    const val RELATIONS = "relations/{cid}"
    const val CHAT_SETTINGS = "chat-settings/{cid}"
    const val SUMMARIES = "summaries/{cid}"
    const val CHARACTER_STATE = "character-state/{cid}"
    const val ADDRESS_TERMS = "address-terms/{cid}"
    const val WEEKLY_REPORT = "weekly-report/{cid}"
    const val ABOUT_ME = "about-me"
    const val DIARIES = "diaries/{cid}"
    const val MILESTONES = "milestones/{cid}"
    const val INVITATIONS = "invitations/{cid}"
    const val CONFLICTS = "conflicts/{cid}"
    const val ALBUM = "album/{cid}"
    const val RELATION_UNLOCKS = "relation-unlocks/{cid}"
    const val WORLD = "world/{cid}"
    const val MEMORIES = "memories/{cid}"
    const val PERSONA = "persona/{cid}"
    const val PROVIDERS = "providers"
    const val SETTINGS = "settings"
    const val ADULT_CHARACTERS = "adult-characters"
    const val QUICK_REPLIES = "quick-replies/{cid}"
    const val USER_PERSONAS = "user-personas"
    const val REGEX_RULES = "regex-rules"
    const val LOGS = "logs"
    const val PROACTIVE = "proactive/{cid}"
    const val STORY_SAVES = "story-saves/{cid}"
    const val DATA_TOOLS = "data-tools"
    private fun enc(v: String): String = java.net.URLEncoder.encode(v, "UTF-8").replace("+", "%20")
    fun chat(cid: String, msg: String? = null, chatId: String? = null): String {
        val params = buildList {
            if (!msg.isNullOrBlank()) add("msg=${enc(msg)}")
            if (!chatId.isNullOrBlank()) add("chat=${enc(chatId)}")
        }
        return "chat/$cid" + if (params.isEmpty()) "" else "?" + params.joinToString("&")
    }
    fun stageChat(cid: String, sid: String, msg: String? = null): String {
        val base = "stage-chat/$cid/$sid"
        return if (msg.isNullOrBlank()) base else "$base?msg=${enc(msg)}"
    }
    fun openings(cid: String) = "openings/$cid"
    fun examples(cid: String) = "examples/$cid"
    fun groupChat(gid: String) = "group/$gid"
    fun proactive(cid: String) = "proactive/$cid"
    fun growth(cid: String) = "growth/$cid"
    fun growthGoals(cid: String) = "growth-goals/$cid"
    fun growthEvents(cid: String) = "growth-events/$cid"
    fun growthCheckup(cid: String) = "growth-checkup/$cid"
    fun stateVars(cid: String) = "state-vars/$cid"
    fun life(cid: String) = "life/$cid"
    fun relations(cid: String) = "relations/$cid"
    fun chatSettings(cid: String) = "chat-settings/$cid"
    fun summaries(cid: String) = "summaries/$cid"
    fun characterState(cid: String) = "character-state/$cid"
    fun addressTerms(cid: String) = "address-terms/$cid"
    fun weeklyReport(cid: String) = "weekly-report/$cid"
    fun diaries(cid: String) = "diaries/$cid"
    fun milestones(cid: String) = "milestones/$cid"
    fun invitations(cid: String) = "invitations/$cid"
    fun conflicts(cid: String) = "conflicts/$cid"
    fun album(cid: String) = "album/$cid"
    fun relationUnlocks(cid: String) = "relation-unlocks/$cid"
    fun world(cid: String) = "world/$cid"
    fun memories(cid: String) = "memories/$cid"
    fun persona(cid: String) = "persona/$cid"
    fun quickReplies(cid: String) = "quick-replies/$cid"
    fun storySaves(cid: String) = "story-saves/$cid"
}

@Composable
fun AppNav(vm: AppViewModel) {
    val localServerStarting = vm.localServerStarting.collectAsState().value
    val uiScale by vm.uiScale.collectAsState()
    val baseDensity = LocalDensity.current
    if (localServerStarting) {
        // 本机服务尚未就绪：只显示等待页，不挂载 NavHost/LoginScreen/CharacterListScreen，也不启动 API 请求副作用。
        AppTheme {
            CompositionLocalProvider(
                LocalDensity provides Density(baseDensity.density * uiScale, baseDensity.fontScale)
            ) {
                LocalServerStartingScreen()
            }
        }
        return
    }
    val nav = rememberNavController()
    val token = vm.token.collectAsState().value
    val unlocked = vm.unlocked.collectAsState().value
    val start = if (token.isNullOrBlank()) Routes.LOGIN else Routes.CHARACTERS

    LaunchedEffect(token, unlocked) {
        if (token.isNullOrBlank()) {
            if (nav.currentDestination?.route != Routes.LOGIN) {
                nav.navigate(Routes.LOGIN) { popUpTo(0) { inclusive = true } }
            }
        } else {
            // 首次安装自动登录 / 重新登录使 token 从空变非空：仍在登录页时进入主界面。
            // 锁屏时 NavHost 未组合，等解锁后 NavHost 按当前 token 以 CHARACTERS 为起点显示。
            if (unlocked && nav.currentDestination?.route == Routes.LOGIN) {
                nav.navigate(Routes.CHARACTERS) { popUpTo(Routes.LOGIN) { inclusive = true } }
            }
            vm.refreshStageLabel()
            // 默认锁定：本机未解锁时幂等关闭服务器全局深度内容开关（不删数据、不动逐角色开关）。
            if (unlocked) vm.enforceAdultLockIfNeeded()
            // 启动时查一次记忆整理是否连续失败，有记录就提示一次（下次整理成功后记录清除）。
            if (unlocked) vm.notifyExtractAlert()
        }
    }
    val pendingChat = vm.pendingOpenChat.collectAsState().value
    LaunchedEffect(pendingChat, token, unlocked) {
        if (!token.isNullOrBlank() && unlocked && !pendingChat.isNullOrBlank()) {
            nav.navigate(Routes.chat(pendingChat)) { launchSingleTop = true }
            vm.consumePendingOpenChat()
        }
    }
    val toast = vm.toast.collectAsState().value
    if (!toast.isNullOrBlank()) {
        LaunchedEffect(toast) {
            kotlinx.coroutines.delay(2500)
            vm.clearToast()
        }
    }

    AppTheme {
        CompositionLocalProvider(
            LocalDensity provides Density(baseDensity.density * uiScale, baseDensity.fontScale)
        ) {
        if (!unlocked && !token.isNullOrBlank()) {
            LockScreen(vm)
            return@CompositionLocalProvider
        }
        Scaffold(
            containerColor = Wx.Bg,
            snackbarHost = {
                if (!toast.isNullOrBlank()) Snackbar { Text(toast) }
            },
        ) { padding ->
            NavHost(
                navController = nav,
                startDestination = start,
                modifier = Modifier.padding(padding).fillMaxSize(),
                enterTransition = {
                    if (initialState.destination.route == Routes.LOGIN) fadeIn(tween(NAV_ENTER_MS))
                    else slideInHorizontally(tween(NAV_ENTER_MS)) { it / 10 } + fadeIn(tween(NAV_ENTER_MS))
                },
                exitTransition = {
                    if (targetState.destination.route == Routes.LOGIN) fadeOut(tween(NAV_EXIT_MS))
                    else slideOutHorizontally(tween(NAV_EXIT_MS)) { -it / 16 } + fadeOut(tween(NAV_EXIT_MS))
                },
                popEnterTransition = {
                    if (targetState.destination.route == Routes.LOGIN) fadeIn(tween(NAV_ENTER_MS))
                    else slideInHorizontally(tween(NAV_ENTER_MS)) { -it / 16 } + fadeIn(tween(NAV_ENTER_MS))
                },
                popExitTransition = {
                    if (initialState.destination.route == Routes.LOGIN) fadeOut(tween(NAV_EXIT_MS))
                    else slideOutHorizontally(tween(NAV_EXIT_MS)) { it / 10 } + fadeOut(tween(NAV_EXIT_MS))
                },
            ) {
                composable(Routes.LOGIN) { LoginScreen(vm, nav) }
                composable(Routes.CHARACTERS) { CharacterListScreen(vm, nav) }
                composable(Routes.ROLES) { RoleListScreen(vm, nav) }
                composable(Routes.NEW_CHARACTER) { NewCharacterScreen(vm, nav) }
                composable(Routes.IMPORT_TAVERN_CARD) { ImportTavernCardScreen(vm, nav) }
                composable(Routes.GROUP_NEW) {
                    if (GroupFeature.enabled) NewGroupScreen(vm, nav) else FeatureUnavailableScreen(nav)
                }
                composable(Routes.GROUP_CHAT) {
                    if (GroupFeature.enabled) {
                        GroupChatScreen(vm, nav, it.arguments?.getString("gid").orEmpty())
                    } else {
                        FeatureUnavailableScreen(nav)
                    }
                }
                composable(
                    route = Routes.CHAT,
                    arguments = listOf(
                        navArgument("msg") {
                            type = NavType.StringType
                            nullable = true
                            defaultValue = null
                        },
                        navArgument("chat") {
                            type = NavType.StringType
                            nullable = true
                            defaultValue = null
                        },
                    ),
                ) { entry ->
                    ChatScreen(
                        vm, nav,
                        entry.arguments?.getString("cid").orEmpty(),
                        targetMessageId = entry.arguments?.getString("msg"),
                        initialChatId = entry.arguments?.getString("chat"),
                    )
                }
                composable(
                    route = Routes.STAGE_CHAT,
                    arguments = listOf(
                        navArgument("msg") {
                            type = NavType.StringType
                            nullable = true
                            defaultValue = null
                        },
                    ),
                ) { entry ->
                    ChatScreen(
                        vm, nav,
                        entry.arguments?.getString("cid").orEmpty(),
                        entry.arguments?.getString("sid").orEmpty().ifBlank { null },
                        targetMessageId = entry.arguments?.getString("msg"),
                    )
                }
                composable(Routes.OPENINGS) { OpeningsScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.EXAMPLES) { ExamplesScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.GROWTH) { GrowthScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.GROWTH_GOALS) { GrowthGoalsScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.GROWTH_EVENTS) { GrowthEventsScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.GROWTH_CHECKUP) { GrowthCheckupScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.STATE_VARS) { StateDefsScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.LIFE) { LifeScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.RELATIONS) { RelationsScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.CHAT_SETTINGS) { ChatSettingsScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.SUMMARIES) { SummariesScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.CHARACTER_STATE) { CharacterStateScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.ADDRESS_TERMS) { AddressTermsScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.WEEKLY_REPORT) { GrowthWeeklyScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.ABOUT_ME) { AboutMeScreen(vm, nav) }
                composable(Routes.DIARIES) { DiariesScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.MILESTONES) { MilestonesScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.INVITATIONS) { InvitationsScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.CONFLICTS) { ConflictsScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.ALBUM) { AlbumScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.RELATION_UNLOCKS) { RelationshipUnlocksScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.WORLD) { WorldBookScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.MEMORIES) { MemoryScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.PERSONA) { PersonaScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.PROVIDERS) { ProviderScreen(vm, nav) }
                composable(Routes.SETTINGS) { SettingsScreen(vm, nav) }
                composable(Routes.ADULT_CHARACTERS) { AdultCharactersScreen(vm, nav) }
                composable(Routes.QUICK_REPLIES) {
                    QuickReplyScreen(vm, nav, it.arguments?.getString("cid").orEmpty())
                }
                composable(Routes.USER_PERSONAS) { UserPersonaScreen(vm, nav) }
                composable(Routes.REGEX_RULES) { RegexRulesScreen(vm, nav) }
                composable(Routes.LOGS) { LogScreen(vm, nav) }
                composable(Routes.PROACTIVE) { ProactiveSettingsScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.STORY_SAVES) { StorySavesScreen(vm, nav, it.arguments?.getString("cid").orEmpty()) }
                composable(Routes.DATA_TOOLS) { ToolsScreen(vm, nav) }
            }
        }
        }
    }
}

@Composable
private fun LocalServerStartingScreen() {
    Box(
        Modifier.fillMaxSize().background(Wx.Bg).padding(horizontal = 32.dp),
        contentAlignment = Alignment.Center,
    ) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            CircularProgressIndicator(color = Wx.Green)
            Text(
                "正在准备应用…", fontSize = 15.sp, fontWeight = FontWeight.SemiBold,
                color = Wx.Text, modifier = Modifier.padding(top = 16.dp),
            )
            Text(
                "第一次打开要等几秒", fontSize = 12.sp, color = Wx.Sub,
                modifier = Modifier.padding(top = 6.dp),
            )
        }
    }
}

@Composable
private fun FeatureUnavailableScreen(nav: NavHostController) {
    Box(
        Modifier.fillMaxSize().background(Wx.Bg).padding(24.dp),
        contentAlignment = Alignment.Center,
    ) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Text("该功能暂时关闭", fontSize = 16.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
            TextButton(
                onClick = {
                    if (!nav.popBackStack()) nav.navigate(Routes.CHARACTERS) { launchSingleTop = true }
                },
            ) { Text("返回", color = Wx.Green) }
        }
    }
}

/** 通用浅色页面骨架：返回 + 居中标题 + 可选右侧操作。 */
@Composable
fun PageScaffold(
    title: String,
    vm: AppViewModel,
    nav: NavHostController,
    right: @Composable () -> Unit = {},
    content: @Composable (Modifier) -> Unit,
) {
    Scaffold(
        containerColor = Wx.Bg,
        topBar = {
            Box(Modifier.fillMaxWidth().height(48.dp).background(Wx.Bg)) {
                Box(Modifier.align(Alignment.CenterStart).size(36.dp).clickable { nav.popBackStack() }, contentAlignment = Alignment.Center) {
                    Text("‹", fontSize = 23.sp, color = Wx.Text)
                }
                Text(title, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text,
                    modifier = Modifier.align(Alignment.Center), maxLines = 1)
                Row(Modifier.align(Alignment.CenterEnd), verticalAlignment = Alignment.CenterVertically) {
                    right()
                }
            }
        },
    ) { padding -> content(Modifier.padding(padding)) }
}
