import {outboundDestination} from '@/lib/site/outbound-links';

const params = new URLSearchParams(window.location.search);
const raw = params.get('url');
const url = raw ? outboundDestination(raw) : null;
const link = document.querySelector<HTMLAnchorElement>(
  '[data-outbound-continue]',
);
const destination = document.querySelector<HTMLElement>('[data-outbound-url]');
const valid = document.querySelector<HTMLElement>('[data-outbound-valid]');
const invalid = document.querySelector<HTMLElement>('[data-outbound-invalid]');

if (
  url &&
  link &&
  !link.hasAttribute('href') &&
  destination &&
  valid &&
  invalid
) {
  destination.textContent = url.href;
  link.href = url.href;
  link.hidden = false;
  valid.hidden = false;
  invalid.hidden = true;
}

function configureBackLink(source: string | null): void {
  const back = document.querySelector<HTMLAnchorElement>(
    '[data-outbound-back]',
  );

  const sourceUrl = source?.startsWith('/')
    ? outboundDestination(source, new URL(location.origin))
    : null;

  if (back && sourceUrl?.origin === location.origin) {
    back.href = sourceUrl.href;
  } else {
    back?.addEventListener('click', event => {
      if (
        !document.referrer ||
        new URL(document.referrer).origin !== location.origin
      ) {
        return;
      }
      if (window.history.length < 2) {
        return;
      }
      event.preventDefault();
      window.history.back();
    });
  }
}
configureBackLink(params.get('from'));
