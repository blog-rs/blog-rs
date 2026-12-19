<script setup lang="ts">
/**
 * 自绘日期时间选择器（封禁对话框用）。
 *
 * 值与原生 `datetime-local` 完全兼容（`YYYY-MM-DDTHH:mm`，本地时区），
 * 以便复用 `lib/datetime` 的 `toDatetimeLocalValue` / `datetimeLocalToRfc3339`。
 */
import {computed, onBeforeUnmount, ref, watch} from 'vue';

import {parseWallClock} from '@/lib/datetime';
import {t} from '../i18n';

const props = defineProps<{
  modelValue: string;
  /** 无障碍标签。 */
  label?: string;
}>();

const emit = defineEmits<{'update:modelValue': [value: string]}>();

const open = ref(false);
const root = ref<HTMLElement | null>(null);

const WEEKDAYS = computed(() =>
  t('admin.ban.weekdays')
    .split(',')
    .map(day => day.trim()),
);

function pad(value: number): string {
  return String(value).padStart(2, '0');
}

function nowParts(): {
  year: number;
  month: number;
  day: number;
  hour: number;
  minute: number;
} {
  const now = new Date();
  return {
    year: now.getFullYear(),
    month: now.getMonth() + 1,
    day: now.getDate(),
    hour: now.getHours(),
    minute: now.getMinutes(),
  };
}

const selected = computed(() => parseWallClock(props.modelValue));

const cursor = ref<{year: number; month: number}>(
  (() => {
    const current = selected.value ?? nowParts();
    return {year: current.year, month: current.month};
  })(),
);

watch(open, value => {
  if (!value) {
    return;
  }
  const current = selected.value ?? nowParts();
  cursor.value = {year: current.year, month: current.month};
});

/** 当前显示的月历单元格（前置空白用 null 占位）。 */
const cells = computed<Array<number | null>>(() => {
  const {year, month} = cursor.value;
  const firstWeekday = new Date(year, month - 1, 1).getDay(); // 0 = 周日
  const offset = (firstWeekday + 6) % 7; // 周一开头
  const daysInMonth = new Date(year, month, 0).getDate();
  const result: Array<number | null> = Array.from({length: offset}, () => null);
  for (let day = 1; day <= daysInMonth; day += 1) {
    result.push(day);
  }
  return result;
});

const monthLabel = computed(() =>
  t('admin.ban.monthLabel', {
    year: cursor.value.year,
    month: cursor.value.month,
  }),
);

function shiftMonth(delta: number): void {
  const next = new Date(cursor.value.year, cursor.value.month - 1 + delta, 1);
  cursor.value = {year: next.getFullYear(), month: next.getMonth() + 1};
}

function sameDay(day: number): boolean {
  const current = selected.value;
  return (
    current !== null &&
    current.year === cursor.value.year &&
    current.month === cursor.value.month &&
    current.day === day
  );
}

function defaultTime(): {hour: number; minute: number} {
  if (selected.value) {
    return {hour: selected.value.hour, minute: selected.value.minute};
  }
  const soon = new Date(Date.now() + 60 * 60 * 1000);
  return {hour: soon.getHours(), minute: soon.getMinutes()};
}

function emitValue(
  year: number,
  month: number,
  day: number,
  hour: number,
  minute: number,
): void {
  emit(
    'update:modelValue',
    `${year}-${pad(month)}-${pad(day)}T${pad(hour)}:${pad(minute)}`,
  );
}

function pickDay(day: number): void {
  const time = defaultTime();
  emitValue(cursor.value.year, cursor.value.month, day, time.hour, time.minute);
}

function setHour(hour: number): void {
  const current = selected.value ?? {...nowParts(), second: 0};
  emitValue(current.year, current.month, current.day, hour, current.minute);
}

function setMinute(minute: number): void {
  const current = selected.value ?? {...nowParts(), second: 0};
  emitValue(current.year, current.month, current.day, current.hour, minute);
}

function quick(days: number): void {
  const target = new Date();
  // 「今天」默认取一小时后，避免选到刚刚过去的时间。
  if (days === 0) {
    target.setTime(target.getTime() + 60 * 60 * 1000);
  } else {
    target.setDate(target.getDate() + days);
  }
  const current = nowParts();
  emitValue(
    target.getFullYear(),
    target.getMonth() + 1,
    target.getDate(),
    current.hour,
    current.minute,
  );
  open.value = false;
}

function display(): string {
  const current = selected.value;
  if (!current) {
    return '';
  }
  return t('admin.ban.dateTimeValue', {
    year: current.year,
    month: pad(current.month),
    day: pad(current.day),
    hour: pad(current.hour),
    minute: pad(current.minute),
  });
}

function onDocumentClick(event: MouseEvent): void {
  if (!open.value) {
    return;
  }
  if (root.value && !root.value.contains(event.target as Node)) {
    open.value = false;
  }
}

function onKeydown(event: KeyboardEvent): void {
  if (event.key === 'Escape') {
    open.value = false;
  }
}

watch(open, value => {
  if (value) {
    document.addEventListener('mousedown', onDocumentClick);
    document.addEventListener('keydown', onKeydown);
  } else {
    document.removeEventListener('mousedown', onDocumentClick);
    document.removeEventListener('keydown', onKeydown);
  }
});

onBeforeUnmount(() => {
  document.removeEventListener('mousedown', onDocumentClick);
  document.removeEventListener('keydown', onKeydown);
});
</script>

<template>
  <div ref="root" class="dtp">
    <button
      type="button"
      class="dtp__trigger"
      :class="{'dtp__trigger--empty': !selected}"
      :aria-label="label"
      aria-haspopup="dialog"
      :aria-expanded="open"
      data-testid="datetime-trigger"
      @click="open = !open"
    >
      <span>{{ selected ? display() : t('admin.ban.pickDateTime') }}</span>
      <svg viewBox="0 0 24 24" aria-hidden="true" class="dtp__icon">
        <rect x="3" y="5" width="18" height="16" rx="2" />
        <path d="M8 3v4M16 3v4M3 10h18" />
      </svg>
    </button>

    <div v-if="open" class="dtp__popover" role="dialog" :aria-label="label">
      <div class="dtp__header">
        <button
          type="button"
          class="dtp__nav"
          :aria-label="t('admin.ban.prevMonth')"
          @click="shiftMonth(-1)"
        >
          ‹
        </button>
        <strong>{{ monthLabel }}</strong>
        <button
          type="button"
          class="dtp__nav"
          :aria-label="t('admin.ban.nextMonth')"
          @click="shiftMonth(1)"
        >
          ›
        </button>
      </div>

      <div class="dtp__weekdays">
        <span v-for="day in WEEKDAYS" :key="day">{{ day }}</span>
      </div>

      <div class="dtp__grid">
        <template v-for="(day, index) in cells" :key="index">
          <span v-if="day === null" class="dtp__blank"></span>
          <button
            v-else
            type="button"
            class="dtp__day"
            :class="{'dtp__day--selected': sameDay(day)}"
            @click="pickDay(day)"
          >
            {{ day }}
          </button>
        </template>
      </div>

      <div class="dtp__time">
        <label class="dtp__time-field">
          <span>{{ t('admin.ban.hour') }}</span>
          <select
            class="field"
            :value="selected?.hour ?? nowParts().hour"
            @change="
              setHour(Number(($event.target as HTMLSelectElement).value))
            "
          >
            <option v-for="hour in 24" :key="hour" :value="hour - 1">
              {{ pad(hour - 1) }}
            </option>
          </select>
        </label>
        <label class="dtp__time-field">
          <span>{{ t('admin.ban.minute') }}</span>
          <select
            class="field"
            :value="selected?.minute ?? 0"
            @change="
              setMinute(Number(($event.target as HTMLSelectElement).value))
            "
          >
            <option v-for="minute in 60" :key="minute" :value="minute - 1">
              {{ pad(minute - 1) }}
            </option>
          </select>
        </label>
      </div>

      <div class="dtp__quick">
        <button type="button" class="btn btn-small" @click="quick(0)">
          {{ t('admin.ban.today') }}
        </button>
        <button type="button" class="btn btn-small" @click="quick(1)">
          {{ t('admin.ban.tomorrow') }}
        </button>
        <button type="button" class="btn btn-small" @click="quick(7)">
          {{ t('admin.ban.inSevenDays') }}
        </button>
        <button type="button" class="btn btn-small" @click="quick(30)">
          {{ t('admin.ban.inThirtyDays') }}
        </button>
      </div>

      <div class="dtp__footer">
        <button
          type="button"
          class="btn btn-primary btn-small"
          @click="open = false"
        >
          {{ t('common.action.confirm') }}
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.dtp {
  position: relative;
}

.dtp__trigger {
  display: flex;
  align-items: center;
  gap: 0.5rem;
  width: 100%;
  padding: 0.45rem 0.65rem;
  border: 1px solid var(--border);
  border-radius: var(--radius);
  background-color: var(--surface);
  color: var(--fg);
  font: inherit;
  text-align: start;
  cursor: pointer;
}

.dtp__trigger:hover {
  border-color: var(--accent);
}

.dtp__trigger--empty {
  color: var(--fg-muted);
}

.dtp__icon {
  width: 1.1rem;
  height: 1.1rem;
  margin-inline-start: auto;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.6;
  stroke-linecap: round;
}

.dtp__popover {
  position: absolute;
  z-index: 40;
  inset-block-start: calc(100% + 0.35rem);
  inset-inline-start: 0;
  width: 19rem;
  padding: 0.85rem;
  border: 1px solid var(--border);
  border-radius: var(--radius-lg);
  background-color: var(--surface);
  box-shadow: var(--shadow);
}

.dtp__header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-block-end: 0.5rem;
}

.dtp__nav {
  width: 1.9rem;
  height: 1.9rem;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--surface);
  color: var(--fg);
  font-size: 1.1rem;
  line-height: 1;
  cursor: pointer;
}

.dtp__nav:hover {
  border-color: var(--accent);
}

.dtp__weekdays,
.dtp__grid {
  display: grid;
  grid-template-columns: repeat(7, 1fr);
  gap: 0.15rem;
}

.dtp__weekdays span {
  padding-block: 0.2rem;
  text-align: center;
  font-size: 0.72rem;
  color: var(--fg-muted);
}

.dtp__day {
  aspect-ratio: 1;
  border: 1px solid transparent;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--fg);
  font: inherit;
  font-size: 0.85rem;
  cursor: pointer;
}

.dtp__day:hover {
  border-color: var(--accent);
}

.dtp__day--selected {
  background-color: var(--accent);
  color: var(--accent-fg);
}

.dtp__time {
  display: flex;
  gap: 0.6rem;
  margin-block-start: 0.75rem;
}

.dtp__time-field {
  display: flex;
  flex: 1;
  align-items: center;
  gap: 0.4rem;
  font-size: 0.8rem;
  color: var(--fg-muted);
}

.dtp__time-field .field {
  padding-block: 0.25rem;
}

.dtp__quick {
  display: flex;
  flex-wrap: wrap;
  gap: 0.35rem;
  margin-block-start: 0.75rem;
}

.dtp__footer {
  display: flex;
  justify-content: flex-end;
  margin-block-start: 0.75rem;
}
</style>
