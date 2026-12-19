<script setup lang="ts">
/**
 * 滑块开关：等价于复选框，用于布尔型设置与选项。
 *
 * 内部仍是原生 `input[type=checkbox]`（键盘、表单语义与测试友好），
 * 视觉上渲染成滑块；`role="switch"` 提供开关语义。
 */
defineProps<{
  modelValue: boolean;
  /** 原生 input 的 id（与外部 label 关联时用）。 */
  id?: string;
  /** 透传到 input 的 data-testid。 */
  testid?: string;
  disabled?: boolean;
  /** 滑块右侧文案；也可用默认插槽。 */
  label?: string;
  /** 无可见文案时的无障碍名称。 */
  ariaLabel?: string;
}>();

const emit = defineEmits<{'update:modelValue': [value: boolean]}>();

function onChange(event: Event): void {
  const input = event.target;
  if (input instanceof HTMLInputElement) {
    emit('update:modelValue', input.checked);
  }
}
</script>

<template>
  <label class="toggle" :class="{'toggle--disabled': disabled}">
    <input
      :id="id"
      class="toggle__input"
      type="checkbox"
      role="switch"
      :checked="modelValue"
      :aria-checked="modelValue"
      :aria-label="ariaLabel"
      :disabled="disabled"
      :data-testid="testid"
      @change="onChange"
    />
    <span class="toggle__track" aria-hidden="true">
      <span class="toggle__thumb"></span>
    </span>
    <span v-if="label || $slots.default" class="toggle__label">
      <slot>{{ label }}</slot>
    </span>
  </label>
</template>

<style scoped>
.toggle {
  display: inline-flex;
  align-items: center;
  gap: 0.55rem;
  cursor: pointer;
  user-select: none;
}

.toggle--disabled {
  cursor: not-allowed;
  opacity: 0.55;
}

.toggle__input {
  position: absolute;
  width: 1px;
  height: 1px;
  margin: 0;
  opacity: 0;
  pointer-events: none;
}

.toggle__track {
  position: relative;
  flex: none;
  width: 2.55rem;
  height: 1.45rem;
  border-radius: 999px;
  background-color: var(--border);
  box-shadow: inset 0 1px 2px rgb(0 0 0 / 0.12);
  transition: background-color 160ms ease;
}

.toggle__thumb {
  position: absolute;
  inset-block-start: 0.18rem;
  inset-inline-start: 0.18rem;
  width: 1.09rem;
  height: 1.09rem;
  border-radius: 50%;
  background-color: #fff;
  box-shadow: 0 1px 3px rgb(0 0 0 / 0.28);
  transition: transform 180ms cubic-bezier(0.22, 0.61, 0.36, 1);
}

.toggle__input:checked + .toggle__track {
  background-color: var(--accent);
}

.toggle__input:checked + .toggle__track .toggle__thumb {
  transform: translateX(1.1rem);
}

.toggle__input:focus-visible + .toggle__track {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
}

.toggle__label {
  font-size: 0.9rem;
  color: var(--fg-muted);
}
</style>
