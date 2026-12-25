import type {APIRoute} from 'astro';
import {resolveSiteUrl} from '@/lib/config/build-env.mjs';

const DISALLOWED_SCRAPERS = [
  'GPTBot',
  'CCBot',
  'Bytespider',
  'ClaudeBot',
  'Claude-User',
  'Claude-SearchBot',
  'Claude-Web',
  'anthropic-ai',
  'Amazonbot',
  'PetalBot',
  'SemrushBot',
  'AhrefsBot',
  'MJ12bot',
  'DotBot',
  'DataForSeoBot',
];

export const GET: APIRoute = ({site}) => {
  const sitemapUrl = new URL('/sitemap-index.xml', site ?? resolveSiteUrl());
  const scraperBlocks = DISALLOWED_SCRAPERS.map(
    bot => `User-agent: ${bot}\nDisallow: /`,
  ).join('\n\n');
  const body = [
    'User-agent: *',
    'Allow: /',
    'Disallow: /admin/',
    'Disallow: /api/',
    'Disallow: /out/',
    'Disallow: /en/out/',
    'Disallow: /search',
    'Disallow: /en/search',
    '',
    scraperBlocks,
    '',
    `Sitemap: ${sitemapUrl}`,
    '',
  ].join('\n');
  return new Response(body, {
    headers: {'Content-Type': 'text/plain; charset=utf-8'},
  });
};
