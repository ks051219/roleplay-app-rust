package com.dragon.roleplay.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

class UserErrorTextTest {

    @Test
    fun networkErrorsHideJavaClassNames() {
        assertEquals(
            "连不上服务器，请检查网络，或确认服务已启动后再试。",
            userErrorText("network_error", "ConnectException"),
        )
        assertEquals(
            "服务器迟迟没有回应，请稍后再试。",
            userErrorText("network_error", "SocketTimeoutException"),
        )
    }

    @Test
    fun authErrorsAreChinese() {
        assertEquals("登录已过期，请重新登录。", userErrorText("unauthorized", "Missing or invalid token"))
        assertEquals("用户名或密码不对，请重新输入。", userErrorText("invalid_credentials", "Invalid username or password"))
        assertEquals("登录尝试太频繁，请稍后再试。", userErrorText("too_many_attempts"))
        assertEquals(
            "远程服务器需要使用 HTTPS 地址，请把地址改成 https:// 开头。",
            userErrorText("insecure_base_url"),
        )
        assertEquals(
            "远程服务器需要使用 HTTPS 地址，请把地址改成 https:// 开头。",
            userErrorText("network_error", "CLEARTEXT communication to example.com not permitted"),
        )
        assertEquals(
            "远程服务器需要使用 HTTPS 地址，请把地址改成 https:// 开头。",
            userErrorText("network_error", "UnknownServiceException"),
        )
    }

    @Test
    fun knownValidationAndSeedErrors() {
        assertEquals(
            "性别只能选：女、男、其他。",
            userErrorText("validation_error", "gender must be one of: 女, 男, 其他"),
        )
        assertEquals(
            "AI 返回的角色初稿不完整，请重新拟一次。",
            userErrorText("validation_error", "Invalid seed JSON"),
        )
    }

    @Test
    fun budgetLengthAndTruncationErrors() {
        assertEquals(
            "这次要带的内容太多了，放不下。请把消息说短一点，或到「设置 → 回复设置」把“一次能带多少内容”调大。",
            userErrorText("prompt_budget_exceeded", "上下文预算不足：提示词加回复长度超过 65536 tokens 上限"),
        )
        assertEquals(
            "这条消息太长了（大约 1200 字，上限 500 字），请缩短后再发。",
            userErrorText("message_too_long", "用户消息过长：约 1200 tokens，超过单条上限 500 tokens，请缩短后重试"),
        )
        assertEquals("单次回复最多多少字要填 1–8192。", userErrorText("generation_budget_invalid", "回复长度必须在 1 到 8192 之间"))
        assertEquals("一次能带多少内容要填 4000–65536。", userErrorText("generation_budget_invalid", "上下文预算必须在 4000 到 65536 之间"))
        assertEquals("会参考最近多少条消息要填大于 0 的数。", userErrorText("generation_budget_invalid", "历史消息条数必须大于 0"))
        assertEquals("设置没有保存成功，请重新输入后再试。", userErrorText("generation_budget_invalid", "generation 必须是 JSON 对象"))
        assertEquals(
            "回复写到最大字数了，没写完。请重新生成，或到「设置 → 回复设置」把“单次回复最多多少字”调大。",
            userErrorText("response_truncated", "回复达到长度上限，内容未写完，请重新生成或调大最大回复长度"),
        )
    }

    @Test
    fun providerAndUpstreamErrors() {
        assertEquals(
            "还没设置聊天用的 AI：请到「设置 → AI 服务设置」填好服务地址、模型和 API Key。",
            userErrorText("upstream_not_configured", "Main channel is not configured"),
        )
        assertEquals(
            "AI 服务暂时用不了（可能额度不足、被限流或密钥不对），请检查设置后再试。",
            userErrorText("upstream_not_configured", "All provider candidates failed: candidate 1: upstream_not_configured"),
        )
        assertEquals(
            "AI 服务暂时用不了（可能额度不足、被限流或密钥不对），已试过备用服务仍未成功，请检查设置后再试。",
            userErrorText("bad_response", "All provider candidates failed: candidate 1: timeout; candidate 2: timeout"),
        )
        assertEquals(
            "AI 服务拒绝了这次请求：API Key 不对或已失效，请检查后重试。",
            userErrorText("upstream_4xx", "Upstream provider returned 401 Unauthorized"),
        )
        assertEquals(
            "AI 这次没有返回内容，请重试；如果一直这样，请换一个模型或服务。",
            userErrorText("upstream_bad_response", "Upstream returned empty content"),
        )
        assertEquals(
            "AI 这次没有返回内容，请重试；如果一直这样，请换一个模型或服务。",
            userErrorText("upstream_bad_response", "All provider candidates failed: candidate 1: empty"),
        )
        assertEquals(
            "没读到 AI 服务的配置，请到「设置 → AI 服务设置」检查后再试。",
            userErrorText("internal_error", "Provider configuration error"),
        )
        assertEquals(
            "应用内部出错了，请重试；如果一直出现，请到「设置 → 诊断日志」导出日志给开发者。",
            userErrorText("internal_error", "Internal server error"),
        )
    }

    @Test
    fun chineseMessageIsPreservedAndGetsNextStep() {
        assertEquals("服务端中文原因。请稍后再试。", userErrorText("validation_error", "服务端中文原因"))
        assertEquals("服务端中文原因，请重试", userErrorText("some_new_code", "服务端中文原因，请重试"))
        assertEquals("角色不存在，请刷新后再试", userErrorText("http_404", "角色不存在，请刷新后再试"))
        // “请求参数错误”里的“请”不是操作建议，仍应补下一步
        assertEquals(
            "请求参数错误。请稍后再试。",
            userErrorText("some_new_code", "请求参数错误"),
        )
        assertEquals(
            "请求参数错误，请检查填写内容",
            userErrorText("some_new_code", "请求参数错误，请检查填写内容"),
        )
        assertEquals(
            "保存失败，重新生成",
            userErrorText("some_new_code", "保存失败，重新生成"),
        )
    }

    @Test
    fun unknownErrorsNeverExposeCodeOrEnglish() {
        val unknown = userErrorText("some_unknown_code", "NullPointerException")
        assertFalse(unknown.contains("some_unknown_code"))
        assertFalse(unknown.contains("NullPointerException"))
        assertEquals("请求没有成功，请稍后再试。", unknown)
        assertEquals("请求没有成功，请稍后再试。", userErrorText("", ""))
    }
    @Test
    fun p1ChatTheaterAndOpeningErrors() {
        assertEquals(
            "这条回复不太像她会说的话，可以长按重新生成。",
            userErrorText("out_of_character", "回复偏离角色，可长按重新生成"),
        )
        assertEquals(
            "当前只能写普通内容，这次回复没有采用。请换个话题再试。",
            userErrorText("adult_content_blocked", "当前仅支持非深度内容，本次回复未采用，请调整话题后重试"),
        )
        assertEquals(
            "这场小剧场已经结束，请回到普通聊天继续。",
            userErrorText("theater_ended", "Theater session has ended（小剧场已结束，无法继续发送）"),
        )
        assertEquals(
            "找不到这场小剧场，可能已经结束，请回到普通聊天重新开始。",
            userErrorText("theater_not_found", "Theater session not found"),
        )
        assertEquals(
            "这次没生成出开场内容，请再试一次。",
            userErrorText("opening_failed", "开场白生成失败，请重试"),
        )
    }

    @Test
    fun p1ObjectNotFoundAndGeneric404() {
        assertEquals(
            "找不到这个角色，可能已经被删除。请返回上一页刷新后再试。",
            userErrorText("character_not_found", "Character not found"),
        )
        assertEquals(
            "找不到这条背景设定，可能已经被删除。请返回上一页刷新后再试。",
            userErrorText("world_entry_not_found", "World entry not found"),
        )
        assertEquals(
            "找不到这条记忆，可能已经被删除。请返回上一页刷新后再试。",
            userErrorText("memory_not_found", "Memory not found"),
        )
        assertEquals(
            "找不到这段前情提要，可能已经被删除。请返回上一页刷新后再试。",
            userErrorText("summary_not_found", "Summary not found"),
        )
        assertEquals(
            "找不到这篇日记，可能已经被删除。请返回上一页刷新后再试。",
            userErrorText("diary_not_found", "Diary entry not found"),
        )
        assertEquals(
            "找不到这个纪念日，可能已经被删除。请返回上一页刷新后再试。",
            userErrorText("milestone_not_found", "Milestone not found"),
        )
        assertEquals(
            "找不到这段开场内容，可能已经被删除。请返回上一页刷新后再试。",
            userErrorText("opening_not_found", "Opening not found"),
        )
        assertEquals(
            "找不到这个示例，可能已经被删除。请返回上一页刷新后再试。",
            userErrorText("example_not_found", "Example not found"),
        )
        assertEquals(
            "找不到这份存档，可能已经被删除。请返回上一页刷新后再试。",
            userErrorText("save_not_found", "Story save not found"),
        )
        assertEquals(
            "找不到这段聊天，可能已经被删除。请返回上一页刷新后再试。",
            userErrorText("chat_not_found", "Chat not found"),
        )
        assertEquals(
            "这份背景设定里没有可用的内容。",
            userErrorText("worldbook_empty", "No importable worldbook entries"),
        )
        assertEquals(
            "没找到对应的内容，请返回上一页再试；若仍出现，请更新到最新版。",
            userErrorText("not_found", "Not found"),
        )
        assertEquals(
            "没找到对应的内容，请返回上一页再试；若仍出现，请更新到最新版。",
            userErrorText("http_404", "Request failed"),
        )
    }

    @Test
    fun p1ProviderParamDbAndPasswordErrors() {
        assertEquals(
            "服务地址要用以 https:// 开头的公网网址；如果服务在本机或局域网，请让服务器管理员打开允许内网的设置。",
            userErrorText(
                "upstream_url_not_allowed",
                "base_url must use https/public address (set UPSTREAM_ALLOW_PRIVATE=true for local relays)",
            ),
        )
        assertEquals(
            "这套 AI 服务正在使用（或被设为备用），请先取消使用后再删。",
            userErrorText("conflict", "profile is in use"),
        )
        assertEquals(
            "这套 AI 服务已被这些备用设置引用：A, B，请先取消后再操作。",
            userErrorText("conflict", "profile is referenced by fallback_profiles of: A, B"),
        )
        assertEquals(
            "已经有同名的 AI 服务，请换个名字。",
            userErrorText("conflict", "profile already exists"),
        )
        assertEquals(
            "保存 AI 服务配置失败，请检查服务器上是否可写；或联系维护者。",
            userErrorText("internal_error", "Cannot write provider configuration"),
        )
        assertEquals(
            "找不到这套 AI 服务，可能已经被删除。请返回上一页刷新后再试。",
            userErrorText("profile_not_found", "Provider profile not found"),
        )
        assertEquals(
            "请求出了点问题，请重试；如果反复出现，请导出诊断日志给开发者。",
            userErrorText("validation_error", "session_id 与 chat_id 只能提供一个"),
        )
        assertEquals(
            "请求出了点问题，请重试；如果反复出现，请导出诊断日志给开发者。",
            userErrorText("validation_error", "invalid type filter"),
        )
        assertEquals(
            "本机数据暂时打不开，请稍后重试；如果一直这样，请重启应用。",
            userErrorText("db_unavailable", "Database is unavailable or locked"),
        )
        assertEquals(
            "本机数据暂时打不开，请稍后重试；如果一直这样，请重启应用。",
            userErrorText("db_error", "Database error"),
        )
        assertEquals(
            "当前暂不支持这种 AI 服务接口，请到「设置 → AI 服务设置」改用 OpenAI 兼容接口。",
            userErrorText("adapter_not_implemented", "Provider type 'anthropic' is not implemented"),
        )
        assertEquals(
            "当前密码不对，请重新输入。",
            userErrorText("invalid_password", "Current password is incorrect"),
        )
    }

}
