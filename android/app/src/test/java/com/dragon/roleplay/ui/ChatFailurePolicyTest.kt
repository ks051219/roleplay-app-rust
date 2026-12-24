package com.dragon.roleplay.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** 聊天空消息提示与重新生成防重复策略的纯 JVM 测试。 */
class ChatFailurePolicyTest {

    @Test
    fun outOfCharacter_showsToastOnce_notDisconnected_andClearsStreamState() {
        val plan = ChatFailurePolicy.planStreamError("out_of_character", "这条回复不太像她会说的话，可以长按重新生成")
        assertTrue(plan.outOfCharacter)
        assertFalse(plan.validationFailure)
        assertEquals("这条回复不太像她会说的话，可以长按重新生成", plan.displayMessage)
        assertTrue("出戏提示只走一次 toast", plan.showToast)
        assertFalse("出戏提示不再同时写错误条", plan.showErrorBar)
        assertFalse("出戏提示没有需要保留的错误条", ChatFailurePolicy.preserveErrorBarOnReconnect(plan))
        assertFalse("出戏不是网络断开，不显示重连", plan.markDisconnected)
        assertTrue("仍需刷新历史展示已保存的原文", plan.refreshHistory)
        assertTrue(plan.clearBusy)
        assertTrue(plan.clearPartial)
        assertTrue(plan.clearLocalPlaceholder)
    }

    @Test
    fun adultContentErrors_showToast_clearPartialAndPlaceholder_notDisconnected() {
        for ((code, message) in listOf(
            "adult_content_blocked" to "当前只能写普通内容，这次回复没有采用。请换个话题再试。",
            "adult_content_disabled" to "当前只能写普通内容，这次回复没有采用。请换个话题再试。",
        )) {
            val plan = ChatFailurePolicy.planStreamError(code, message)
            assertEquals(message, plan.displayMessage)
            assertFalse(plan.outOfCharacter)
            assertFalse(plan.validationFailure)
            assertTrue("深度内容错误只走一次 toast", plan.showToast)
            assertFalse("深度内容错误不再同时写错误条", plan.showErrorBar)
            assertFalse("深度内容错误不是网络断开，不显示重连", plan.markDisconnected)
            assertFalse("深度内容错误不保留错误条到重连", ChatFailurePolicy.preserveErrorBarOnReconnect(plan))
            assertTrue(plan.clearBusy)
            assertTrue("必须清掉已流出的 partial", plan.clearPartial)
            assertTrue("必须清掉本地占位，避免把失败内容当成功消息", plan.clearLocalPlaceholder)
            assertTrue("刷新历史对齐服务端（不保存露骨回复）", plan.refreshHistory)
        }
        assertEquals("当前只能写普通内容，这次回复没有采用。请换个话题再试。", ChatFailurePolicy.planStreamError("adult_content_blocked", null).displayMessage)
        assertEquals("当前只能写普通内容，这次回复没有采用。请换个话题再试。", ChatFailurePolicy.planStreamError("adult_content_disabled", "  ").displayMessage)
        // 非流式 409 JSON（群聊/重新生成/动作失败）同样走 errorMessage，需得到相同中文兜底。
        assertEquals("当前只能写普通内容，这次回复没有采用。请换个话题再试。", ChatFailurePolicy.errorMessage("adult_content_blocked", null))
        assertEquals("当前只能写普通内容，这次回复没有采用。请换个话题再试。", ChatFailurePolicy.errorMessage(" adult_content_disabled ", ""))
        assertEquals("服务端自定义原因", ChatFailurePolicy.errorMessage("adult_content_blocked", " 服务端自定义原因 "))
    }

    @Test
    fun responseTruncated_showsToast_refreshesHistory_notDisconnected() {
        val message = ChatFailurePolicy.RESPONSE_TRUNCATED_FALLBACK
        val plan = ChatFailurePolicy.planStreamError("response_truncated", message)
        assertEquals(message, plan.displayMessage)
        assertFalse(plan.outOfCharacter)
        assertFalse(plan.validationFailure)
        assertTrue("截断是内容终态，提示一次 toast", plan.showToast)
        assertFalse("不得误报断线错误条", plan.showErrorBar)
        assertFalse("不得置为网络断线或触发自动重连", plan.markDisconnected)
        assertFalse(ChatFailurePolicy.preserveErrorBarOnReconnect(plan))
        assertTrue("刷新历史展示服务端保存的 failed 半截并允许重新生成", plan.refreshHistory)
        assertTrue(plan.clearBusy)
        assertTrue(plan.clearPartial)
        assertTrue(plan.clearLocalPlaceholder)
        assertEquals(ChatFailurePolicy.RESPONSE_TRUNCATED_FALLBACK, ChatFailurePolicy.planStreamError("response_truncated", null).displayMessage)
        assertEquals(ChatFailurePolicy.RESPONSE_TRUNCATED_FALLBACK, ChatFailurePolicy.errorMessage(" response_truncated ", ""))
    }

    @Test
    fun outOfCharacter_usesServerMessageAndFallsBackWhenMissing() {
        assertEquals("自定义出戏提示", ChatFailurePolicy.planStreamError("out_of_character", "自定义出戏提示").displayMessage)
        assertEquals(
            ChatFailurePolicy.OUT_OF_CHARACTER_FALLBACK,
            ChatFailurePolicy.planStreamError("out_of_character", "  ").displayMessage,
        )
    }

    @Test
    fun validationError_keepsErrorBarWithServerChineseMessage_andNoReconnect() {
        for (code in listOf("validation_error", "generation_budget_invalid", "message_too_long", "prompt_budget_exceeded")) {
            val plan = ChatFailurePolicy.planStreamError(code, "服务端中文校验原因")
            assertTrue(plan.validationFailure)
            assertFalse(plan.outOfCharacter)
            assertTrue("错误条保留中文原因", plan.showErrorBar)
            assertTrue("校验错误条跨 reconnect 保留", ChatFailurePolicy.preserveErrorBarOnReconnect(plan))
            assertFalse("校验错误只保留常驻错误条，不重复 Snackbar", plan.showToast)
            assertFalse("校验失败不置为断线", plan.markDisconnected)
            assertFalse("校验失败不自动重连，避免错误条被清掉", plan.refreshHistory)
            assertTrue(plan.clearBusy)
            assertTrue(plan.clearPartial)
            assertTrue(plan.clearLocalPlaceholder)
        }
        assertEquals(
            "服务端中文校验原因。请稍后再试。",
            ChatFailurePolicy.planStreamError("validation_error", "服务端中文校验原因").displayMessage,
        )
        assertEquals(
            "设置没有保存成功，请重新输入后再试。",
            ChatFailurePolicy.planStreamError("generation_budget_invalid", "服务端中文校验原因").displayMessage,
        )
        assertEquals(
            "这条消息太长了，请缩短后再发。",
            ChatFailurePolicy.planStreamError("message_too_long", "服务端中文校验原因").displayMessage,
        )
        assertEquals(
            "这次要带的内容太多了，放不下。请把消息说短一点，或到「设置 → 回复设置」把“一次能带多少内容”调大。",
            ChatFailurePolicy.planStreamError("prompt_budget_exceeded", "服务端中文校验原因").displayMessage,
        )
        assertTrue(ChatFailurePolicy.isValidationFailure("anything", 422))
        assertFalse(ChatFailurePolicy.isValidationFailure("network_error", 0))
    }

    @Test
    fun promptBudgetExceeded_fromHttp500_isValidation_andKeepsErrorBarWithoutReconnect() {
        val plan = ChatFailurePolicy.planStreamError("prompt_budget_exceeded", "上下文预算不足，请调高上下文预算")
        assertTrue(plan.validationFailure)
        assertEquals(
            "这次要带的内容太多了，放不下。请把消息说短一点，或到「设置 → 回复设置」把“一次能带多少内容”调大。",
            plan.displayMessage,
        )
        assertTrue(plan.showErrorBar)
        assertFalse("校验错误不重复 toast", plan.showToast)
        assertFalse("不误判为断线", plan.markDisconnected)
        assertFalse("不自动重连", plan.refreshHistory)
        assertTrue(ChatFailurePolicy.preserveErrorBarOnReconnect(plan))
        assertTrue(ChatFailurePolicy.isValidationFailure("prompt_budget_exceeded", 500))
        assertTrue(ChatFailurePolicy.isValidationFailure(" prompt_budget_exceeded ", 0))
    }

    @Test
    fun networkError_prefersMessage_andFallsBackToCodeOnlyWhenMessageBlank() {
        val withMessage = ChatFailurePolicy.planStreamError("bad_response", "上游流中断")
        assertEquals("上游流中断。请稍后再试。", withMessage.displayMessage)
        assertTrue(withMessage.showToast)
        assertTrue(withMessage.showErrorBar)
        assertTrue(withMessage.markDisconnected)
        assertTrue(withMessage.refreshHistory)

        val withoutMessage = ChatFailurePolicy.planStreamError("bad_response", " ")
        assertEquals(
            "AI 这次没有返回内容，请重试；如果一直这样，请换一个模型或服务。",
            withoutMessage.displayMessage,
        )
        assertEquals(
            "AI 这次没有返回内容，请重试；如果一直这样，请换一个模型或服务。",
            ChatFailurePolicy.errorMessage("bad_response", null),
        )
    }

    @Test
    fun regenerateFailureMessage_usesSameErrorMessageHelper() {
        assertEquals("单次回复最多多少字要填 1–8192。", ChatFailurePolicy.errorMessage("generation_budget_invalid", "回复长度必须在 1 到 8192 之间"))
        assertEquals("填写的内容不符合要求，请检查后再试。", ChatFailurePolicy.errorMessage("validation_error", ""))
        assertTrue(ChatFailurePolicy.isValidationFailure("validation_error", 422))
    }

    @Test
    fun regenerateOutOfCharacterToast_prefersServerMessageAndFallsBack() {
        assertEquals("服务端自定义提示", ChatFailurePolicy.regenerateSuccessToast(true, "服务端自定义提示"))
        assertEquals(ChatFailurePolicy.OUT_OF_CHARACTER_FALLBACK, ChatFailurePolicy.regenerateSuccessToast(true, " "))
        assertNull(ChatFailurePolicy.regenerateSuccessToast(false, "不应提示"))
    }

    @Test
    fun canStartRegenerate_blocksWhileBusyOrRegenerating() {
        assertTrue(ChatFailurePolicy.canStartRegenerate(isBusy = false, isRegenerating = false))
        assertFalse(ChatFailurePolicy.canStartRegenerate(isBusy = true, isRegenerating = false))
        assertFalse(ChatFailurePolicy.canStartRegenerate(isBusy = false, isRegenerating = true))
        assertFalse(ChatFailurePolicy.canStartRegenerate(isBusy = true, isRegenerating = true))
    }

    @Test
    fun regenerateGate_keepsBlockPriority_andStartsOnlyWhenWritableAssistantAndIdle() {
        assertEquals(
            RegenerateGate.READ_ONLY,
            ChatFailurePolicy.regenerateGate(canWrite = false, isAssistant = true, isBusy = false, isRegenerating = false),
        )
        assertEquals(
            RegenerateGate.IGNORE,
            ChatFailurePolicy.regenerateGate(canWrite = true, isAssistant = false, isBusy = false, isRegenerating = false),
        )
        assertEquals(
            RegenerateGate.REGENERATING,
            ChatFailurePolicy.regenerateGate(canWrite = true, isAssistant = true, isBusy = true, isRegenerating = true),
        )
        assertEquals(
            RegenerateGate.BUSY,
            ChatFailurePolicy.regenerateGate(canWrite = true, isAssistant = true, isBusy = true, isRegenerating = false),
        )
        assertEquals(
            RegenerateGate.START,
            ChatFailurePolicy.regenerateGate(canWrite = true, isAssistant = true, isBusy = false, isRegenerating = false),
        )
    }
    @Test
    fun oldChatFallbackMessagesAreNormalizedToP1Wording() {
        assertEquals(
            ChatFailurePolicy.OUT_OF_CHARACTER_FALLBACK,
            ChatFailurePolicy.planStreamError("out_of_character", "回复偏离角色，可长按重新生成").displayMessage,
        )
        assertEquals(
            ChatFailurePolicy.ADULT_CONTENT_BLOCKED_FALLBACK,
            ChatFailurePolicy.errorMessage("adult_content_blocked", "当前仅支持非深度内容，本次回复未采用，请调整话题后重试"),
        )
    }

}
