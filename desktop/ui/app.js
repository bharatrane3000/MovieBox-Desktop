const state = {
  view: 'discover',
  provider: 'moviebox',
  discoverPreset: 'trending',
  discoverPage: 1,
  discoverItems: [],
  continueWatching: [],
  animeCategory: 'hindi',
  animePage: 1,
  animeQuery: '',
  animeHasNext: false,
  animeItems: [],
  animeSections: [],
  fmCategory: 'movies',
  fmPage: 1,
  fmQuery: '',
  fmHasNext: false,
  fmItems: [],
  searchItems: [],
  tvChannels: [],
  tvPlaylists: [],
  tvCategory: 'All',
  tvLimit: 180,
  customStreams: [],
  csCategory: 'All',
  csEditingId: null,
  libraryTab: 'cw',
  libraryData: { continue_watching: [], history: [], favorites: [] },
  health: null,
  settings: null,
  modal: {
    details: null,
    isFavorite: false,
    watchedEpisodes: new Set(),
    season: 1,
    episode: 1,
    releases: [],
    animeStreams: [],
    subtitles: [],
    selectedReleaseIdx: 0,
    selectedAnimeStreamIdx: 0,
    selectedMirrorIdx: 0,
    selectedSubUrl: '',
  },
  dlPollTimer: null,
};

const $ = (id) => document.getElementById(id);

function esc(s) {
  return String(s ?? '').replace(/[&<>"']/g, (c) => (
    { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]
  ));
}

function posterSrc(url) {
  if (!url || !/^https?:\/\//i.test(url)) return '';
  return `/api/poster?url=${encodeURIComponent(url)}`;
}

function formatBytes(bytes) {
  if (!bytes || bytes <= 0) return '0 MB';
  const mb = bytes / (1024 * 1024);
  if (mb >= 1024) return `${(mb / 1024).toFixed(2)} GB`;
  return `${mb.toFixed(1)} MB`;
}

function formatTime(secs) {
  const s = Math.max(0, Math.floor(secs || 0));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const r = s % 60;
  if (h > 0) return `${h}h ${m}m`;
  return `${m}m ${r}s`;
}

function toast(msg, type = 'info') {
  const el = document.createElement('div');
  el.className = `toast ${type}`;
  el.textContent = msg;
  $('toastStack').appendChild(el);
  setTimeout(() => el.remove(), 3800);
}

async function api(path, options = {}) {
  const res = await fetch(path, {
    headers: { 'Content-Type': 'application/json' },
    ...options,
  });
  const data = await res.json().catch(() => ({ ok: false, error: 'Invalid server response' }));
  if (!res.ok || data.ok === false) {
    throw new Error(data.error || `Request failed (${res.status})`);
  }
  return data;
}

function closeMobileDrawer() {
  $('appSidebar')?.classList.remove('open');
  $('drawerBackdrop')?.classList.add('hidden');
}

function switchView(view) {
  state.view = view;
  closeMobileDrawer();
  document.querySelectorAll('.nav-item, .mobile-nav-btn').forEach((b) => b.classList.toggle('active', b.dataset.view === view));
  document.querySelectorAll('.view').forEach((v) => v.classList.toggle('active', v.id === `view-${view}`));
  if (view === 'anime' && state.animeItems.length === 0 && state.animeSections.length === 0) loadAnime(false);
  if (view === 'fullmovies' && state.fmItems.length === 0) loadFullMovies(false);
  if (view === 'streams') loadCustomStreams();
  if (view === 'downloads') loadDownloads();
  if (view === 'library') loadLibrary();
  if (view === 'tv' && state.tvChannels.length === 0) loadTvChannels();
  if (view === 'settings') loadSettings();
}

function renderSkeletons(container, count = 12) {
  container.innerHTML = Array.from({ length: count }, () => '<div class="skeleton"></div>').join('');
}

function makeMediaCard(item, opts = {}) {
  const card = document.createElement('div');
  card.className = 'media-card';
  const src = posterSrc(item.poster_url || item.cover_url);
  const mediaType = item.media_type === 'series' || item.stype === 2 ? 'Series' : 'Movie';
  const year = item.year || item.release_year || '';
  const rating = item.rating ? `★ ${Number(item.rating).toFixed(1)}` : '';
  const prov = item.provider || 'moviebox';

  card.innerHTML = `
    <div class="poster-box">
      ${src
        ? `<img src="${src}" loading="lazy" alt="${esc(item.title)}" onerror="this.outerHTML='<div class=poster-fallback>${esc(item.title)}</div>'" />`
        : `<div class="poster-fallback">${esc(item.title)}</div>`}
      <span class="card-badge-top">${esc(mediaType)}</span>
      ${rating ? `<span class="card-rating">${rating}</span>` : ''}
      <div class="card-hover-play"><div class="play-circle">▶</div></div>
    </div>
    <div class="card-body">
      <div class="card-title">${esc(item.title)}</div>
      <div class="card-meta">
        <span>${esc(year || prov)}</span>
        <span>${esc(prov)}</span>
      </div>
    </div>
  `;

  if (opts.onRemove) {
    const bar = document.createElement('div');
    bar.className = 'card-actions-bar';
    const rm = document.createElement('button');
    rm.className = 'btn-ghost btn-sm';
    rm.textContent = 'Remove';
    rm.onclick = (e) => {
      e.stopPropagation();
      opts.onRemove();
    };
    bar.appendChild(rm);
    card.appendChild(bar);
  }

  card.onclick = () => openDetails(prov, item.id || item.subject_id, item);
  return card;
}

function handlePlayResponse(data, prefix = 'Playing') {
  const resumeMsg = data.resumed_from_seconds > 0
    ? ` (resuming at ${formatTime(data.resumed_from_seconds)})`
    : '';
  if (
    (data.playback_mode === 'android_tv' || data.playback_mode === 'android_external') &&
    window.MovieBoxAndroid &&
    typeof window.MovieBoxAndroid.playVideo === 'function'
  ) {
    window.MovieBoxAndroid.playVideo(JSON.stringify(data));
    toast(`${prefix} in ${data.player}${resumeMsg}`, 'ok');
    return;
  }
  toast(`${prefix} in ${data.player}${resumeMsg}`, 'ok');
}

window.movieboxOnPlayerClosed = function () {
  if (state.view === 'discover') {
    loadDiscover(false);
  } else if (state.view === 'library') {
    loadLibrary();
  }
};

async function initHealth() {
  try {
    const data = await api('/api/health');
    state.health = data;
    if (data.platform === 'android') {
      if (data.is_tv && typeof window.movieboxEnableTvMode === 'function') {
        window.movieboxEnableTvMode();
      }
      $('appVersion').textContent = data.is_tv ? `v${data.version} · TV` : `v${data.version} · Android`;
      const browseBtn = $('browseFolderBtn');
      const openDirBtn = $('openDownloadDirBtn');
      const dlOpenBtn = $('dlOpenFolderBtn');
      if (browseBtn) browseBtn.classList.add('hidden');
      if (openDirBtn) openDirBtn.classList.add('hidden');
      if (dlOpenBtn) dlOpenBtn.classList.add('hidden');
    } else {
      $('appVersion').textContent = `v${data.version}`;
    }
    const pill = $('playerStatusPill');
    const txt = $('playerStatusText');
    pill.classList.remove('ready', 'warn');
    if (data.players && data.players.length > 0) {
      pill.classList.add('ready');
      txt.textContent = data.platform === 'android'
        ? (data.is_tv ? 'TV Player Ready' : 'Android Player Ready')
        : `${data.players.map((p) => p.label).join(' / ')} Ready`;
    } else {
      pill.classList.add('warn');
      txt.textContent = 'No mpv/VLC detected';
    }
    const playerSel = $('settingPlayer');
    if (playerSel && Array.isArray(data.players) && data.players.length > 0) {
      const currentVal = playerSel.value;
      playerSel.innerHTML = `<option value="auto">Auto (Best Available)</option>` +
        data.players.map((p) => `<option value="${esc(p.key)}">${esc(p.label)}</option>`).join('');
      if (currentVal && playerSel.querySelector(`option[value="${currentVal}"]`)) {
        playerSel.value = currentVal;
      }
    }
  } catch (err) {
    toast(`Backend health error: ${err.message}`, 'err');
  }
}

async function loadDiscover(append = false) {
  const grid = $('discoverGrid');
  if (!append) {
    state.discoverPage = 1;
    renderSkeletons(grid, 12);
  }
  try {
    const data = await api(`/api/home?tab=2&page=${state.discoverPage}&preset=${encodeURIComponent(state.discoverPreset)}`);
    const items = data.items || [];
    state.discoverItems = append ? state.discoverItems.concat(items) : items;
    state.continueWatching = data.continue_watching || [];
    renderHero(state.discoverItems[0]);
    renderContinueWatching();
    grid.innerHTML = '';
    state.discoverItems.forEach((item) => grid.appendChild(makeMediaCard(item)));
    $('discoverLoadMore').classList.toggle('hidden', items.length === 0);
  } catch (err) {
    grid.innerHTML = `<div class="empty-state"><h3>Could not load catalog</h3><p>${esc(err.message)}</p></div>`;
  }
}

function renderHero(item) {
  const hero = $('heroBanner');
  if (!item) {
    hero.classList.add('hidden');
    return;
  }
  const src = posterSrc(item.poster_url);
  const typeLabel = item.media_type === 'series' ? 'Featured Series' : 'Featured Movie';
  const rating = item.rating ? `<span class="rating-chip">★ ${Number(item.rating).toFixed(1)} IMDb</span>` : '';
  hero.classList.remove('hidden');
  hero.innerHTML = `
    <div class="hero-bg" style="background-image:url('${src}')"></div>
    <div class="hero-gradient"></div>
    <div class="hero-content">
      ${src ? `<img class="hero-poster" src="${src}" alt="${esc(item.title)}" />` : ''}
      <div class="hero-meta">
        <span class="hero-tag">${typeLabel}</span>
        <h1 class="hero-title">${esc(item.title)}</h1>
        <div class="hero-sub">
          ${rating}
          ${item.year ? `<span>${esc(item.year)}</span>` : ''}
          <span>MovieBox Catalog</span>
        </div>
        <div class="btn-row" style="margin-top:6px;">
          <button class="btn-primary" id="heroOpenBtn">▶ Watch / Details</button>
        </div>
      </div>
    </div>
  `;
  $('heroOpenBtn').onclick = () => openDetails(item.provider || 'moviebox', item.id, item);
}

function renderContinueWatching() {
  const sec = $('continueSection');
  const row = $('continueRow');
  if (!state.continueWatching || state.continueWatching.length === 0) {
    sec.classList.add('hidden');
    return;
  }
  sec.classList.remove('hidden');
  row.innerHTML = '';
  state.continueWatching.forEach((item) => {
    const pct = item.duration_seconds > 0
      ? Math.min(100, Math.round((item.progress_seconds / item.duration_seconds) * 100))
      : 15;
    const sub = item.stype === 2
      ? `S${String(item.season).padStart(2, '0')}E${String(item.episode).padStart(2, '0')} · ${formatTime(item.progress_seconds)}`
      : `${formatTime(item.progress_seconds)} watched`;
    const card = document.createElement('div');
    card.className = 'cw-card';
    const src = posterSrc(item.cover_url);
    card.innerHTML = `
      <div class="cw-thumb">
        ${src ? `<img src="${src}" alt="${esc(item.title)}" />` : ''}
        <div class="cw-progress-track"><div class="cw-progress-fill" style="width:${pct}%"></div></div>
      </div>
      <div class="cw-info">
        <div class="cw-title">${esc(item.title)}</div>
        <div class="cw-sub">${esc(sub)}</div>
      </div>
    `;
    card.onclick = () => openDetails(item.provider, item.subject_id, item);
    row.appendChild(card);
  });
}

function mapAnimeCard(c) {
  return {
    id: c.id || c.url,
    provider: 'animeworld',
    title: c.title,
    media_type: c.is_movie ? 'movie' : 'series',
    year: c.badge || (c.is_movie ? 'Movie' : 'Anime'),
    poster_url: c.poster_url,
  };
}

async function loadAnime(append = false) {
  const sectionsWrap = $('animeSectionsWrap');
  const grid = $('animeGrid');
  const loadMoreBtn = $('animeLoadMore');
  if (!append) {
    state.animePage = 1;
    sectionsWrap.innerHTML = '';
    renderSkeletons(grid, 12);
  }
  loadMoreBtn.classList.add('hidden');

  try {
    const endpoint = state.animeQuery
      ? `/api/anime/search?q=${encodeURIComponent(state.animeQuery)}&page=${state.animePage}`
      : `/api/anime/home?category=${encodeURIComponent(state.animeCategory)}&page=${state.animePage}`;
    const data = await api(endpoint);
    const items = (data.items || []).map(mapAnimeCard);
    const sections = (!state.animeQuery && state.animePage === 1 && Array.isArray(data.sections) && data.sections.length > 0)
      ? data.sections
      : [];

    state.animeHasNext = !!data.has_next;

    if (sections.length > 0) {
      state.animeSections = sections;
      state.animeItems = items;
      grid.innerHTML = '';
      sectionsWrap.innerHTML = '';
      sections.forEach((sec) => {
        const block = document.createElement('div');
        block.className = 'shelf-section';
        block.innerHTML = `<div class="section-header"><h2>${esc(sec.title)}</h2></div><div class="poster-grid"></div>`;
        const secGrid = block.querySelector('.poster-grid');
        (sec.items || []).forEach((c) => secGrid.appendChild(makeMediaCard(mapAnimeCard(c))));
        sectionsWrap.appendChild(block);
      });
    } else {
      if (!append) {
        sectionsWrap.innerHTML = '';
        state.animeSections = [];
        state.animeItems = items;
        grid.innerHTML = '';
      } else {
        state.animeItems = state.animeItems.concat(items);
      }
      if (state.animeItems.length === 0) {
        grid.innerHTML = `<div class="empty-state" style="grid-column:1/-1"><div class="empty-icon">⛩</div><h3>No anime found</h3><p>${state.animeQuery ? `No matches for "${esc(state.animeQuery)}".` : 'Try another language or category pill above.'}</p></div>`;
      } else {
        items.forEach((item) => grid.appendChild(makeMediaCard(item)));
      }
    }

    loadMoreBtn.classList.toggle('hidden', !state.animeHasNext);
  } catch (err) {
    if (!append) {
      sectionsWrap.innerHTML = '';
      grid.innerHTML = `<div class="empty-state" style="grid-column:1/-1"><h3>Failed to load WatchAnimeWorld</h3><p>${esc(err.message)}</p></div>`;
    }
    toast(err.message, 'err');
  }
}

async function loadFullMovies(append = false) {
  const grid = $('fmGrid');
  const loadMoreBtn = $('fmLoadMore');
  if (!append) {
    state.fmPage = 1;
    renderSkeletons(grid, 12);
  }
  loadMoreBtn.classList.add('hidden');

  try {
    const endpoint = state.fmQuery
      ? `/api/search?q=${encodeURIComponent(state.fmQuery)}&provider=fourkhdhub&page=1`
      : `/api/fullmovies/home?category=${encodeURIComponent(state.fmCategory)}&page=${state.fmPage}`;
    const data = await api(endpoint);
    const items = data.items || [];
    state.fmHasNext = !state.fmQuery && !!data.has_next;

    if (!append) {
      state.fmItems = items;
      grid.innerHTML = '';
    } else {
      state.fmItems = state.fmItems.concat(items);
    }

    if (state.fmItems.length === 0) {
      grid.innerHTML = `<div class="empty-state" style="grid-column:1/-1"><div class="empty-icon">🎞</div><h3>No titles found</h3><p>${state.fmQuery ? `No matches for "${esc(state.fmQuery)}".` : 'Try another category pill above.'}</p></div>`;
    } else {
      items.forEach((item) => grid.appendChild(makeMediaCard(item)));
    }
    loadMoreBtn.classList.toggle('hidden', !state.fmHasNext);
  } catch (err) {
    if (!append) {
      grid.innerHTML = `<div class="empty-state" style="grid-column:1/-1"><h3>Failed to load Full Movies</h3><p>${esc(err.message)}</p></div>`;
    }
    toast(err.message, 'err');
  }
}

async function performSearch(query) {
  const q = query.trim();
  if (!q) return;
  $('suggestionsBox').classList.add('hidden');
  switchView('search');
  $('searchHeading').textContent = `Results for "${q}"`;
  $('searchEmpty').classList.add('hidden');
  const grid = $('searchGrid');
  renderSkeletons(grid, 10);
  try {
    let items = [];
    if (state.provider === 'animeworld') {
      const data = await api(`/api/anime/search?q=${encodeURIComponent(q)}&page=1`);
      items = (data.items || []).map(mapAnimeCard);
    } else {
      const data = await api(`/api/search?q=${encodeURIComponent(q)}&provider=${encodeURIComponent(state.provider)}&page=1`);
      items = data.items || [];
    }
    state.searchItems = items;
    grid.innerHTML = '';
    if (state.searchItems.length === 0) {
      $('searchEmpty').classList.remove('hidden');
      $('searchEmpty').innerHTML = `<div class="empty-icon">⌕</div><h3>No results found</h3><p>Try another title or switch provider tabs above.</p>`;
      return;
    }
    state.searchItems.forEach((item) => grid.appendChild(makeMediaCard(item)));
  } catch (err) {
    grid.innerHTML = '';
    $('searchEmpty').classList.remove('hidden');
    $('searchEmpty').innerHTML = `<div class="empty-icon">!</div><h3>Search failed</h3><p>${esc(err.message)}</p>`;
  }
}

async function openDetails(provider, id, seedItem = null) {
  const modal = $('detailsModal');
  const body = $('modalBody');
  modal.classList.remove('hidden');
  body.innerHTML = `<div style="padding:40px;text-align:center;color:var(--text-muted)">Loading details...</div>`;

  try {
    if (provider === 'animeworld') {
      const data = await api(`/api/anime/details?id=${encodeURIComponent(id)}`);
      const raw = data.details;
      const d = {
        id: { provider: 'animeworld', value: raw.id },
        title: raw.title,
        poster_url: raw.poster_url || seedItem?.poster_url || seedItem?.cover_url || null,
        media_type: raw.is_series ? 'series' : 'movie',
        year: raw.year || '',
        duration: raw.duration || '',
        genres: raw.genres || [],
        description: raw.description || '',
        credit_left_label: 'Studio / Network',
        director: [raw.studio, raw.network].filter(Boolean).join(' · ') || null,
        credit_right_label: 'Languages',
        stars: (raw.languages && raw.languages.length > 0) ? raw.languages.join(', ') : null,
        seasons: (raw.seasons || []).map((s) => ({
          number: s.season_number,
          episodes: (s.episodes || []).map((e) => ({
            number: e.episode,
            title: e.title,
            url: e.url,
          })),
        })),
      };
      state.modal.details = d;
      state.modal.isFavorite = !!data.is_favorite;
      state.modal.watchedEpisodes = new Set(data.watched_episodes || []);
      let matchedInitial = null;
      if (raw.initial_episode_url) {
        const targetNorm = raw.initial_episode_url.replace(/\/+$/, '').toLowerCase();
        for (const s of d.seasons) {
          const ep = s.episodes.find((e) => e.url.replace(/\/+$/, '').toLowerCase() === targetNorm);
          if (ep) {
            matchedInitial = { season: s.number, episode: ep.number };
            break;
          }
        }
      }
      if (matchedInitial) {
        state.modal.season = matchedInitial.season;
        state.modal.episode = matchedInitial.episode;
      } else if (d.seasons.length > 0) {
        const hist = data.history_item;
        const firstSeason = d.seasons[0];
        const targetSeasonNum = hist?.season > 0 ? hist.season : (seedItem?.season > 0 ? seedItem.season : firstSeason.number);
        const sObj = d.seasons.find((s) => s.number === targetSeasonNum) || firstSeason;
        const firstEp = sObj.episodes?.[0]?.number || 1;
        state.modal.season = sObj.number;
        state.modal.episode = hist?.episode > 0 ? hist.episode : (seedItem?.episode > 0 ? seedItem.episode : firstEp);
      } else {
        state.modal.season = 0;
        state.modal.episode = 0;
      }
      renderDetailsModal();
      await loadModalStreams(false);
      return;
    }

    const data = await api(`/api/details?provider=${encodeURIComponent(provider)}&id=${encodeURIComponent(id)}`);
    const d = data.details;
    if (!d.poster_url && seedItem && (seedItem.poster_url || seedItem.cover_url)) {
      d.poster_url = seedItem.poster_url || seedItem.cover_url;
    }
    state.modal.details = d;
    state.modal.isFavorite = !!data.is_favorite;
    state.modal.watchedEpisodes = new Set(data.watched_episodes || []);
    const isSeries = d.media_type === 'series' || (d.seasons && d.seasons.length > 0);
    if (isSeries) {
      const hist = data.history_item;
      const firstSeason = d.seasons?.[0]?.number || 1;
      state.modal.season = hist?.season > 0 ? hist.season : (seedItem?.season > 0 ? seedItem.season : firstSeason);
      state.modal.episode = hist?.episode > 0 ? hist.episode : (seedItem?.episode > 0 ? seedItem.episode : 1);
    } else {
      state.modal.season = 0;
      state.modal.episode = 0;
    }
    renderDetailsModal();
    await loadModalStreams(false);
  } catch (err) {
    body.innerHTML = `<div class="empty-state"><h3>Failed to load details</h3><p>${esc(err.message)}</p></div>`;
  }
}

function renderDetailsModal() {
  const d = state.modal.details;
  const body = $('modalBody');
  const src = posterSrc(d.poster_url);
  const isSeries = d.media_type === 'series' || (d.seasons && d.seasons.length > 0);
  const chips = [];
  if (d.year) chips.push(`<span class="chip">${esc(d.year)}</span>`);
  if (d.imdb_rating) chips.push(`<span class="chip" style="color:var(--gold)">★ ${esc(d.imdb_rating)}</span>`);
  if (d.duration) chips.push(`<span class="chip">${esc(d.duration)}</span>`);
  (d.genres || []).slice(0, 4).forEach((g) => chips.push(`<span class="chip">${esc(g)}</span>`));

  let dubsHtml = '';
  if (d.dubs && d.dubs.length > 1) {
    dubsHtml = `
      <div class="btn-row" style="margin-top:10px;">
        <span style="font-size:12px;color:var(--text-muted)">Language:</span>
        ${d.dubs.map((dub) => `
          <button class="pill ${dub.subject_id === d.id.value ? 'active' : ''}" data-dub="${esc(dub.subject_id)}">
            ${esc(dub.label || dub.language)}
          </button>
        `).join('')}
      </div>
    `;
  }

  let episodesHtml = '';
  if (isSeries && d.seasons && d.seasons.length > 0) {
    const activeSeasonObj = d.seasons.find((s) => s.number === state.modal.season) || d.seasons[0];
    state.modal.season = activeSeasonObj.number;
    episodesHtml = `
      <div class="episodes-section">
        <div class="section-header" style="margin-bottom:8px;">
          <h3>Seasons &amp; Episodes</h3>
          <div class="pill-group">
            ${d.seasons.map((s) => `
              <button class="pill ${s.number === state.modal.season ? 'active' : ''}" data-season="${s.number}">
                Season ${s.number}
              </button>
            `).join('')}
          </div>
        </div>
        <div class="episodes-grid">
          ${(activeSeasonObj.episodes || []).map((ep) => {
            const watched = state.modal.watchedEpisodes.has(`${activeSeasonObj.number}:${ep.number}`);
            return `
              <button class="ep-btn ${ep.number === state.modal.episode ? 'active' : ''}" data-ep="${ep.number}">
                <span>E${String(ep.number).padStart(2, '0')} ${ep.title ? `· ${esc(ep.title)}` : ''}</span>
                ${watched ? '<span style="color:var(--green)">✓</span>' : ''}
              </button>
            `;
          }).join('')}
        </div>
      </div>
    `;
  }

  body.innerHTML = `
    <div class="details-hero">
      ${src ? `<img class="details-poster" src="${src}" alt="${esc(d.title)}" />` : `<div class="details-poster poster-fallback">${esc(d.title)}</div>`}
      <div class="details-info">
        <h1>${esc(d.title)}</h1>
        <div class="details-chips">${chips.join('')}</div>
        <p class="details-desc">${esc(d.description || 'No overview available.')}</p>
        <div class="details-credits">
          ${d.director ? `<div><strong>${esc(d.credit_left_label || 'Director')}:</strong> ${esc(d.director)}</div>` : ''}
          ${d.stars ? `<div><strong>${esc(d.credit_right_label || 'Cast')}:</strong> ${esc(d.stars)}</div>` : ''}
        </div>
        <div class="btn-row" style="margin-top:12px;">
          <button id="favToggleBtn" class="btn-secondary btn-sm">
            ${state.modal.isFavorite ? '★ Favorited' : '☆ Add to Favorites'}
          </button>
          <button id="modalHdPlayBtn" class="btn-secondary btn-sm" title="Search and watch on HDPlay4u">
            🌐 Watch on HDPlay4u
          </button>
          <button id="modalHelloAnimeBtn" class="btn-secondary btn-sm" title="Search and watch on HelloAnime">
            🍥 Watch on HelloAnime
          </button>
        </div>
        ${dubsHtml}
      </div>
    </div>
    ${episodesHtml}
    <div class="streams-section">
      <div class="section-header" style="margin-bottom:6px;">
        <h3>Available Streams ${isSeries ? `(S${String(state.modal.season).padStart(2,'0')}E${String(state.modal.episode).padStart(2,'0')})` : ''}</h3>
        <button id="refreshStreamsBtn" class="btn-ghost btn-sm">Refresh Streams</button>
      </div>
      <div id="streamsContainer" class="stream-list">
        <div class="muted">Resolving streams...</div>
      </div>
      <div class="playback-controls">
        <div class="btn-row">
          <label for="subtitleSelect" style="font-size:12.5px;color:var(--text-muted)">Subtitle:</label>
          <select id="subtitleSelect"><option value="">None</option></select>
          <select id="mirrorSelect" class="hidden"></select>
        </div>
        <div class="btn-row">
          <button id="modalDownloadBtn" class="btn-secondary" disabled>↓ Download</button>
          <button id="modalPlayBtn" class="btn-primary" disabled>▶ Play in Player</button>
        </div>
      </div>
      <div class="custom-override-bar">
        <div class="input-row">
          <input type="text" id="modalCustomUrlInput" placeholder="Or paste custom stream URL (.m3u8 / .mp4 / .mkv / .mpd) for this title..." />
          <button id="modalCustomPlayBtn" class="btn-secondary btn-sm">▶ Play Custom Link</button>
        </div>
      </div>
    </div>
  `;

  $('favToggleBtn').onclick = toggleFavorite;
  $('modalHdPlayBtn').onclick = () => openSiteInApp('hdplay4u', d.title);
  $('modalHelloAnimeBtn').onclick = () => openSiteInApp('helloanime', d.title);
  $('refreshStreamsBtn').onclick = () => loadModalStreams(true);
  $('modalPlayBtn').onclick = playSelectedStream;
  $('modalDownloadBtn').onclick = downloadSelectedStream;
  $('modalCustomPlayBtn').onclick = async () => {
    const customUrl = $('modalCustomUrlInput').value.trim();
    if (!customUrl) {
      toast('Enter a stream URL first', 'err');
      return;
    }
    try {
      const res = await api('/api/custom-streams/play', {
        method: 'POST',
        body: JSON.stringify({
          url: customUrl,
          title: d.title,
          subtitle_url: $('subtitleSelect').value || null,
        }),
      });
      handlePlayResponse(res, 'Playing custom link');
    } catch (err) {
      toast(err.message, 'err');
    }
  };

  body.querySelectorAll('[data-dub]').forEach((btn) => {
    btn.onclick = () => openDetails(d.id.provider, btn.dataset.dub, d);
  });
  body.querySelectorAll('[data-season]').forEach((btn) => {
    btn.onclick = () => {
      state.modal.season = Number(btn.dataset.season);
      const sObj = d.seasons.find((s) => s.number === state.modal.season);
      state.modal.episode = sObj?.episodes?.[0]?.number || 1;
      renderDetailsModal();
      loadModalStreams(false);
    };
  });
  body.querySelectorAll('[data-ep]').forEach((btn) => {
    btn.onclick = () => {
      state.modal.episode = Number(btn.dataset.ep);
      renderDetailsModal();
      loadModalStreams(false);
    };
  });
}

async function loadModalStreams(refresh = false) {
  const d = state.modal.details;
  const container = $('streamsContainer');
  const isSeries = d.media_type === 'series' || (d.seasons && d.seasons.length > 0);
  container.innerHTML = `<div class="muted">Fetching streams...</div>`;
  $('modalPlayBtn').disabled = true;
  $('modalDownloadBtn').disabled = true;

  if (d.id.provider === 'animeworld') {
    try {
      const sObj = (d.seasons || []).find((s) => s.number === state.modal.season) || d.seasons?.[0];
      const epObj = (sObj?.episodes || []).find((e) => e.number === state.modal.episode) || sObj?.episodes?.[0];
      const epUrl = epObj?.url || d.id.value;
      const data = await api(`/api/anime/streams?episode_url=${encodeURIComponent(epUrl)}`);
      state.modal.animeStreams = data.streams || [];
      state.modal.selectedAnimeStreamIdx = 0;
      renderStreamsList();
    } catch (err) {
      state.modal.animeStreams = [];
      container.innerHTML = `<div class="muted" style="color:#fda4af">Anime stream lookup failed: ${esc(err.message)}</div>`;
    }
    return;
  }

  const siblings = [d.id.value, ...(d.dubs || []).map((x) => x.subject_id)].filter(Boolean).join(',');
  try {
    const url = `/api/streams?provider=${encodeURIComponent(d.id.provider)}&id=${encodeURIComponent(d.id.value)}&season=${state.modal.season}&episode=${state.modal.episode}&is_series=${isSeries}&siblings=${encodeURIComponent(siblings)}&refresh=${refresh}`;
    const data = await api(url);
    state.modal.releases = data.releases || [];
    state.modal.subtitles = data.subtitles || [];
    state.modal.selectedReleaseIdx = 0;
    state.modal.selectedMirrorIdx = 0;
    renderStreamsList();
  } catch (err) {
    container.innerHTML = `<div class="muted" style="color:#fda4af">Stream lookup failed: ${esc(err.message)}</div>`;
  }
}

function renderStreamsList() {
  const container = $('streamsContainer');
  const d = state.modal.details;
  const subSel = $('subtitleSelect');

  if (d && d.id.provider === 'animeworld') {
    const list = state.modal.animeStreams || [];
    subSel.innerHTML = `<option value="">Embedded Multi-Audio</option>`;
    $('mirrorSelect').classList.add('hidden');

    if (!list.length) {
      container.innerHTML = `<div class="muted">No streams found for this episode.</div>`;
      return;
    }

    container.innerHTML = '';
    list.forEach((s, idx) => {
      const row = document.createElement('div');
      row.className = `stream-row ${idx === state.modal.selectedAnimeStreamIdx ? 'active' : ''}`;
      const tag = (s.stream_type || 'hls').toUpperCase();
      const extra = s.downloadable ? 'Direct MP4 (Play + Download)' : 'Multi-Audio HLS (Play Only)';
      row.innerHTML = `
        <div class="stream-main">
          <span class="quality-tag">${esc(tag)}</span>
          <span class="stream-name" title="${esc(s.label)}">${esc(s.label)}</span>
        </div>
        <span class="muted" style="margin:0;white-space:nowrap">${esc(extra)}</span>
      `;
      row.onclick = () => {
        state.modal.selectedAnimeStreamIdx = idx;
        renderStreamsList();
      };
      container.appendChild(row);
    });

    const active = list[state.modal.selectedAnimeStreamIdx];
    const hasMp4Download = list.some((x) => x.downloadable);
    $('modalPlayBtn').disabled = !active;
    $('modalDownloadBtn').disabled = !hasMp4Download;
    return;
  }

  const releases = state.modal.releases;
  subSel.innerHTML = `<option value="">None</option>` + state.modal.subtitles.map((s) => (
    `<option value="${esc(s.url)}">${esc(s.name)}</option>`
  )).join('');

  if (!releases.length) {
    container.innerHTML = `<div class="muted">No streams found for this item/episode.</div>`;
    return;
  }

  container.innerHTML = '';
  let anyPreviewOnly = false;
  releases.forEach((rel, idx) => {
    const row = document.createElement('div');
    row.className = `stream-row ${idx === state.modal.selectedReleaseIdx ? 'active' : ''}`;
    const isPreview = d?.id?.provider === 'moviebox' && rel.mirrors?.[0]?.resolver_url?.includes('/preview/');
    if (isPreview) anyPreviewOnly = true;
    const q = rel.quality || 'Auto';
    const size = rel.size_bytes ? formatBytes(rel.size_bytes) : '';
    const extra = [rel.codec, rel.language, size].filter(Boolean).join(' · ');
    row.innerHTML = `
      <div class="stream-main">
        <span class="quality-tag">${esc(q)}</span>
        ${isPreview ? '<span class="quality-tag" style="background:rgba(245,158,11,0.2);color:#fbbf24">15m Preview</span>' : ''}
        <span class="stream-name" title="${esc(rel.filename)}">${esc(rel.filename)}</span>
      </div>
      <span class="muted" style="margin:0;white-space:nowrap">${esc(extra || rel.mirrors?.[0]?.label || '')}</span>
    `;
    row.onclick = () => {
      state.modal.selectedReleaseIdx = idx;
      state.modal.selectedMirrorIdx = 0;
      renderStreamsList();
    };
    container.appendChild(row);
  });

  if (anyPreviewOnly) {
    const notice = document.createElement('div');
    notice.className = 'muted';
    notice.style.cssText = 'margin-top:8px;padding:8px 10px;border-radius:8px;background:rgba(245,158,11,0.1);color:#fcd34d;display:flex;align-items:center;justify-content:space-between;gap:10px;';
    notice.innerHTML = `
      <span>MovieBox free server caps this title at a 15-min preview. Try Full Movies (4KHDHub) for full playback.</span>
      <button type="button" class="btn-secondary btn-sm" id="jumpToFullMoviesBtn">Search in Full Movies</button>
    `;
    container.appendChild(notice);
    notice.querySelector('#jumpToFullMoviesBtn').onclick = () => {
      const q = d.title || '';
      $('detailsModal').classList.add('hidden');
      switchView('fullmovies');
      if (q) {
        $('fmSearchInput').value = q;
        state.fmQuery = q;
        $('fmSearchClearBtn').classList.remove('hidden');
        loadFullMovies(false);
      }
    };
  }

  const activeRel = releases[state.modal.selectedReleaseIdx];
  const mirrorSel = $('mirrorSelect');
  if (activeRel && activeRel.mirrors && activeRel.mirrors.length > 1) {
    mirrorSel.classList.remove('hidden');
    mirrorSel.innerHTML = activeRel.mirrors.map((m, i) => (
      `<option value="${i}">${esc(m.label)}</option>`
    )).join('');
    mirrorSel.value = String(state.modal.selectedMirrorIdx);
    mirrorSel.onchange = () => { state.modal.selectedMirrorIdx = Number(mirrorSel.value); };
  } else {
    mirrorSel.classList.add('hidden');
  }

  $('modalPlayBtn').disabled = false;
  $('modalDownloadBtn').disabled = false;
}

async function toggleFavorite() {
  const d = state.modal.details;
  if (!d) return;
  try {
    const data = await api('/api/favorites/toggle', {
      method: 'POST',
      body: JSON.stringify({
        provider: d.id.provider,
        subject_id: d.id.value,
        title: d.title,
        cover_url: d.poster_url,
        stype: d.media_type === 'series' ? 2 : 1,
        release_year: d.year || '',
      }),
    });
    state.modal.isFavorite = data.is_favorite;
    $('favToggleBtn').textContent = data.is_favorite ? '★ Favorited' : '☆ Add to Favorites';
    toast(data.is_favorite ? 'Added to Favorites' : 'Removed from Favorites', 'ok');
  } catch (err) {
    toast(err.message, 'err');
  }
}

async function playSelectedStream() {
  const d = state.modal.details;
  if (!d) return;
  const isSeries = d.media_type === 'series' || (d.seasons && d.seasons.length > 0);
  const btn = $('modalPlayBtn');

  if (d.id.provider === 'animeworld') {
    const s = state.modal.animeStreams[state.modal.selectedAnimeStreamIdx];
    if (!s) return;
    btn.disabled = true;
    btn.textContent = 'Launching...';
    try {
      const data = await api('/api/anime/play', {
        method: 'POST',
        body: JSON.stringify({
          subject_id: d.id.value,
          title: d.title,
          cover_url: d.poster_url,
          release_year: d.year,
          duration: d.duration,
          is_series: isSeries,
          season: state.modal.season,
          episode: state.modal.episode,
          episode_url: s.episode_url,
          server: s.server,
          lang_code: s.lang_code,
          part_index: s.part_index,
          stream_url: s.url,
          referer: s.referer,
          stream_label: s.label,
        }),
      });
      handlePlayResponse(data);
    } catch (err) {
      toast(err.message, 'err');
    } finally {
      btn.disabled = false;
      btn.textContent = '▶ Play in Player';
    }
    return;
  }

  const rel = state.modal.releases[state.modal.selectedReleaseIdx];
  if (!rel) return;
  btn.disabled = true;
  btn.textContent = 'Launching...';
  try {
    const data = await api('/api/play', {
      method: 'POST',
      body: JSON.stringify({
        provider: d.id.provider,
        subject_id: d.id.value,
        title: d.title,
        cover_url: d.poster_url,
        is_series: isSeries,
        release_year: d.year,
        duration: d.duration,
        season: state.modal.season,
        episode: state.modal.episode,
        release: rel,
        mirror_index: state.modal.selectedMirrorIdx,
        subtitle_url: $('subtitleSelect').value || null,
      }),
    });
    handlePlayResponse(data);
  } catch (err) {
    toast(err.message, 'err');
  } finally {
    btn.disabled = false;
    btn.textContent = '▶ Play in Player';
  }
}

async function downloadSelectedStream() {
  const d = state.modal.details;
  if (!d) return;
  const isSeries = d.media_type === 'series' || (d.seasons && d.seasons.length > 0);
  const btn = $('modalDownloadBtn');

  if (d.id.provider === 'animeworld') {
    const chosen = state.modal.animeStreams[state.modal.selectedAnimeStreamIdx];
    const target = chosen?.downloadable
      ? chosen
      : state.modal.animeStreams.find((x) => x.downloadable);
    if (!target) {
      toast('No downloadable MP4 stream available for this episode.', 'err');
      return;
    }
    btn.disabled = true;
    try {
      await api('/api/anime/download', {
        method: 'POST',
        body: JSON.stringify({
          subject_id: d.id.value,
          title: d.title,
          is_series: isSeries,
          season: state.modal.season,
          episode: state.modal.episode,
          episode_url: target.episode_url,
          server: target.server,
          lang_code: target.lang_code,
          part_index: target.part_index,
          stream_url: target.url,
          referer: target.referer,
        }),
      });
      toast(`Download started (${target.language || 'MP4'}): ${d.title}`, 'ok');
      loadDownloads();
    } catch (err) {
      toast(err.message, 'err');
    } finally {
      btn.disabled = false;
    }
    return;
  }

  const rel = state.modal.releases[state.modal.selectedReleaseIdx];
  if (!rel) return;
  btn.disabled = true;
  try {
    await api('/api/download', {
      method: 'POST',
      body: JSON.stringify({
        title: d.title,
        is_series: isSeries,
        season: state.modal.season,
        episode: state.modal.episode,
        release: rel,
        mirror_index: state.modal.selectedMirrorIdx,
        subtitle_url: $('subtitleSelect').value || null,
      }),
    });
    toast(`Download started: ${d.title}`, 'ok');
    loadDownloads();
  } catch (err) {
    toast(err.message, 'err');
  } finally {
    btn.disabled = false;
  }
}

async function loadDownloads() {
  try {
    const data = await api('/api/downloads');
    const jobs = data.jobs || [];
    const activeCount = jobs.filter((j) => j.status === 'downloading').length;
    const badge = $('dlBadge');
    badge.textContent = String(activeCount);
    badge.classList.toggle('hidden', activeCount === 0);

    const list = $('downloadsList');
    if (jobs.length === 0) {
      list.innerHTML = `<div class="empty-state"><div class="empty-icon">↓</div><h3>No downloads yet</h3><p>Open any movie or episode and click Download to save it locally.</p></div>`;
      return;
    }
    list.innerHTML = '';
    jobs.forEach((job) => {
      const card = document.createElement('div');
      card.className = 'dl-card';
      const speedMb = (job.bytes_per_second / (1024 * 1024)).toFixed(2);
      const totalStr = job.total ? formatBytes(job.total) : '...';
      const statusLine = job.status === 'downloading'
        ? `${formatBytes(job.downloaded)} / ${totalStr} · ${speedMb} MB/s (${job.progress_pct.toFixed(1)}%)`
        : job.status === 'completed'
        ? `Completed · ${formatBytes(job.downloaded)}`
        : job.status === 'paused'
        ? `Paused at ${formatBytes(job.downloaded)}`
        : `Error: ${job.error || 'Failed'}`;

      card.innerHTML = `
        <div class="dl-top">
          <div>
            <div class="dl-title">${esc(job.title)}</div>
            <div class="dl-meta">${esc(statusLine)}</div>
          </div>
          <div class="btn-row">
            ${job.status === 'completed' ? `<button class="btn-primary btn-sm" data-act="play">▶ Play</button>` : ''}
            ${job.status === 'downloading' ? `<button class="btn-secondary btn-sm" data-act="pause">Pause</button>` : ''}
            ${job.status === 'paused' || job.status === 'error' ? `<button class="btn-primary btn-sm" data-act="resume">Resume</button>` : ''}
            ${state.health?.platform === 'android' ? '' : `<button class="btn-ghost btn-sm" data-act="open">Folder</button>`}
            <button class="btn-ghost btn-sm" data-act="cancel">Remove</button>
          </div>
        </div>
        <div class="progress-bar">
          <div class="progress-bar-fill ${job.status === 'completed' ? 'done' : ''}" style="width:${job.progress_pct}%"></div>
        </div>
      `;
      card.querySelectorAll('[data-act]').forEach((b) => {
        b.onclick = async () => {
          const act = b.dataset.act;
          if (act === 'play') {
            try {
              const res = await api('/api/downloads/play', { method: 'POST', body: JSON.stringify({ id: job.id }) });
              handlePlayResponse(res, `Playing ${job.title}`);
            } catch (err) {
              toast(err.message, 'err');
            }
            return;
          }
          if (act === 'open') {
            await api('/api/system/open-folder', { method: 'POST', body: JSON.stringify({ path: job.target_dir }) });
            return;
          }
          await api('/api/downloads/action', { method: 'POST', body: JSON.stringify({ id: job.id, action: act }) });
          loadDownloads();
        };
      });
      list.appendChild(card);
    });
  } catch (err) {
    console.error(err);
  }
}

async function loadLibrary() {
  try {
    const data = await api('/api/library');
    state.libraryData = data;
    renderLibraryTab();
  } catch (err) {
    toast(err.message, 'err');
  }
}

function renderLibraryTab() {
  const grid = $('libraryGrid');
  const tab = state.libraryTab;
  $('clearHistoryBtn').classList.toggle('hidden', tab !== 'history');
  const list = tab === 'cw'
    ? state.libraryData.continue_watching
    : tab === 'history'
    ? state.libraryData.history
    : state.libraryData.favorites;

  grid.innerHTML = '';
  if (!list || list.length === 0) {
    grid.innerHTML = `<div class="empty-state" style="grid-column:1/-1"><div class="empty-icon">★</div><h3>Nothing here yet</h3><p>Items you watch or favorite will appear here.</p></div>`;
    return;
  }
  list.forEach((item) => {
    grid.appendChild(makeMediaCard(item, {
      onRemove: async () => {
        if (tab === 'favorites') {
          await api('/api/favorites/toggle', {
            method: 'POST',
            body: JSON.stringify({
              provider: item.provider,
              subject_id: item.subject_id,
              title: item.title,
              cover_url: item.cover_url,
              stype: item.stype,
              release_year: item.release_year,
            }),
          });
        } else {
          await api('/api/history/action', {
            method: 'POST',
            body: JSON.stringify({
              action: 'remove',
              provider: item.provider,
              subject_id: item.subject_id,
              season: item.season,
              episode: item.episode,
            }),
          });
        }
        loadLibrary();
      },
    }));
  });
}

const TV_PRESETS = [
  { label: 'India', url: 'https://iptv-org.github.io/iptv/countries/in.m3u' },
  { label: 'Hindi', url: 'https://iptv-org.github.io/iptv/languages/hin.m3u' },
  { label: 'Movies', url: 'https://iptv-org.github.io/iptv/categories/movies.m3u' },
  { label: 'Sports', url: 'https://iptv-org.github.io/iptv/categories/sports.m3u' },
  { label: 'News', url: 'https://iptv-org.github.io/iptv/categories/news.m3u' },
  { label: 'Entertainment', url: 'https://iptv-org.github.io/iptv/categories/entertainment.m3u' },
  { label: 'Music', url: 'https://iptv-org.github.io/iptv/categories/music.m3u' },
];

async function loadTvChannels(refresh = false) {
  const grid = $('tvChannelGrid');
  grid.innerHTML = `<div class="muted">Loading playlists...</div>`;
  try {
    const data = await api(`/api/tv/channels?refresh=${refresh}`);
    state.tvPlaylists = data.playlists || [];
    state.tvChannels = data.channels || [];
    state.tvLimit = 180;
    renderTvView();
  } catch (err) {
    grid.innerHTML = `<div class="empty-state"><h3>Failed to load TV</h3><p>${esc(err.message)}</p></div>`;
  }
}

function renderTvView() {
  const presetWrap = $('tvPresetPills');
  presetWrap.innerHTML = TV_PRESETS.map((p) => {
    const active = state.tvPlaylists.includes(p.url);
    return `<button class="pill ${active ? 'active' : ''}" data-preset-url="${esc(p.url)}">${active ? '✓' : '+'} ${esc(p.label)}</button>`;
  }).join('');
  presetWrap.querySelectorAll('[data-preset-url]').forEach((b) => {
    b.onclick = async () => {
      const url = b.dataset.presetUrl;
      const idx = state.tvPlaylists.indexOf(url);
      const body = idx >= 0 ? { action: 'remove', index: idx } : { action: 'add', source: url };
      const data = await api('/api/tv/playlists', { method: 'POST', body: JSON.stringify(body) });
      state.tvPlaylists = data.playlists;
      state.tvChannels = data.channels;
      state.tvLimit = 180;
      renderTvView();
      toast(idx >= 0 ? 'Playlist removed' : 'Playlist added', 'ok');
    };
  });

  const tags = $('tvPlaylistTags');
  tags.innerHTML = state.tvPlaylists.map((p, idx) => `
    <span class="tag-chip">
      <span>${esc(p)}</span>
      <button class="icon-btn" data-rm-pl="${idx}">✕</button>
    </span>
  `).join('');
  tags.querySelectorAll('[data-rm-pl]').forEach((b) => {
    b.onclick = async () => {
      const data = await api('/api/tv/playlists', {
        method: 'POST',
        body: JSON.stringify({ action: 'remove', index: Number(b.dataset.rmPl) }),
      });
      state.tvPlaylists = data.playlists;
      state.tvChannels = data.channels;
      renderTvView();
    };
  });

  const counts = new Map();
  state.tvChannels.forEach((c) => {
    const g = c.group || 'General';
    counts.set(g, (counts.get(g) || 0) + 1);
  });
  const sortedGroups = [...counts.entries()].sort((a, b) => b[1] - a[1]).map(([g]) => g);
  const groups = ['All', ...sortedGroups].slice(0, 24);
  if (!groups.includes(state.tvCategory)) state.tvCategory = 'All';

  const catWrap = $('tvCategoryPills');
  catWrap.innerHTML = groups.map((g) => (
    `<button class="pill ${g === state.tvCategory ? 'active' : ''}" data-cat="${esc(g)}">${esc(g)}</button>`
  )).join('');
  catWrap.querySelectorAll('[data-cat]').forEach((b) => {
    b.onclick = () => {
      state.tvCategory = b.dataset.cat;
      state.tvLimit = 180;
      renderTvView();
    };
  });

  const q = $('tvFilterInput').value.trim().toLowerCase();
  const allMatching = state.tvChannels.filter((c) => {
    const group = c.group || 'General';
    if (state.tvCategory !== 'All' && group !== state.tvCategory) return false;
    if (q && !c.name.toLowerCase().includes(q) && !group.toLowerCase().includes(q)) return false;
    return true;
  });
  const filtered = allMatching.slice(0, state.tvLimit);

  $('tvCountLabel').textContent = state.tvChannels.length > 0
    ? `Showing ${filtered.length} of ${allMatching.length} matching channels (${state.tvChannels.length} total)`
    : 'No playlists active';
  $('tvLoadMoreBtn').classList.toggle('hidden', filtered.length >= allMatching.length);

  const grid = $('tvChannelGrid');
  if (filtered.length === 0) {
    grid.innerHTML = `<div class="empty-state" style="grid-column:1/-1"><div class="empty-icon">▣</div><h3>No channels loaded</h3><p>Click a Quick Playlist above or paste an M3U / M3U8 URL.</p></div>`;
    return;
  }
  grid.innerHTML = '';
  filtered.forEach((ch) => {
    const card = document.createElement('div');
    card.className = 'tv-card';
    const logo = posterSrc(ch.logo);
    card.innerHTML = `
      ${logo ? `<img class="tv-logo" src="${logo}" loading="lazy" onerror="this.style.display='none'" />` : `<div class="tv-logo" style="display:flex;align-items:center;justify-content:center;color:var(--text-dim)">TV</div>`}
      <div class="tv-info">
        <div class="tv-name">${esc(ch.name)}</div>
        <div class="tv-group">${esc(ch.group || 'Live Channel')}</div>
      </div>
    `;
    card.onclick = async () => {
      try {
        const res = await api('/api/tv/play', {
          method: 'POST',
          body: JSON.stringify({ stream_url: ch.stream_url, title: ch.name }),
        });
        handlePlayResponse(res, `Playing ${ch.name}`);
      } catch (err) {
        toast(err.message, 'err');
      }
    };
    grid.appendChild(card);
  });
}

function resetCustomStreamForm() {
  state.csEditingId = null;
  $('csFormHeading').textContent = 'Play, Add or Change Stream Link';
  $('csSaveBtn').textContent = '+ Save Stream Link';
  $('csCancelEditBtn').classList.add('hidden');
  $('csTitleInput').value = '';
  $('csCategoryInput').value = '';
  $('csUrlInput').value = '';
  $('csSubInput').value = '';
  $('csRefererInput').value = '';
  $('csUaInput').value = '';
}

function readCustomStreamForm() {
  return {
    title: $('csTitleInput').value.trim(),
    category: $('csCategoryInput').value.trim() || 'Custom',
    url: $('csUrlInput').value.trim(),
    subtitle_url: $('csSubInput').value.trim() || null,
    referer: $('csRefererInput').value.trim() || null,
    user_agent: $('csUaInput').value.trim() || null,
  };
}

async function loadCustomStreams() {
  try {
    const data = await api('/api/custom-streams');
    state.customStreams = data.streams || [];
    renderCustomStreams();
  } catch (err) {
    toast(err.message, 'err');
  }
}

function renderCustomStreams() {
  const cats = ['All', ...new Set(state.customStreams.map((s) => s.category || 'Custom'))];
  if (!cats.includes(state.csCategory)) state.csCategory = 'All';
  const pills = $('csCategoryPills');
  pills.innerHTML = cats.map((c) => (
    `<button class="pill ${c === state.csCategory ? 'active' : ''}" data-cs-cat="${esc(c)}">${esc(c)}</button>`
  )).join('');
  pills.querySelectorAll('[data-cs-cat]').forEach((b) => {
    b.onclick = () => {
      state.csCategory = b.dataset.csCat;
      renderCustomStreams();
    };
  });

  const q = $('csFilterInput').value.trim().toLowerCase();
  const list = state.customStreams.filter((s) => {
    if (state.csCategory !== 'All' && (s.category || 'Custom') !== state.csCategory) return false;
    if (q && !s.title.toLowerCase().includes(q) && !s.url.toLowerCase().includes(q)) return false;
    return true;
  });

  const container = $('csList');
  if (list.length === 0) {
    container.innerHTML = `<div class="empty-state"><div class="empty-icon">▶</div><h3>No custom streams found</h3><p>Paste any stream URL above to play or save it.</p></div>`;
    return;
  }
  container.innerHTML = '';
  list.forEach((s) => {
    const card = document.createElement('div');
    card.className = 'dl-card';
    card.innerHTML = `
      <div class="dl-top">
        <div style="min-width:0;">
          <div class="dl-title">${esc(s.title)} <span class="chip" style="margin-left:6px;">${esc(s.category || 'Custom')}</span></div>
          <div class="cs-url-text" title="${esc(s.url)}">${esc(s.url)}</div>
        </div>
        <div class="btn-row">
          <button class="btn-primary btn-sm" data-cs-act="play">▶ Play</button>
          <button class="btn-secondary btn-sm" data-cs-act="edit">✎ Change Link</button>
          <button class="btn-ghost btn-sm" data-cs-act="download">↓ Download</button>
          <button class="btn-ghost btn-sm" data-cs-act="remove">✕</button>
        </div>
      </div>
    `;
    card.querySelector('[data-cs-act="play"]').onclick = async () => {
      try {
        const res = await api('/api/custom-streams/play', { method: 'POST', body: JSON.stringify(s) });
        handlePlayResponse(res, `Playing ${s.title}`);
      } catch (err) {
        toast(err.message, 'err');
      }
    };
    card.querySelector('[data-cs-act="edit"]').onclick = () => {
      state.csEditingId = s.id;
      $('csFormHeading').textContent = `Change Stream Link: ${s.title}`;
      $('csSaveBtn').textContent = '✓ Save Changes';
      $('csCancelEditBtn').classList.remove('hidden');
      $('csTitleInput').value = s.title || '';
      $('csCategoryInput').value = s.category || 'Custom';
      $('csUrlInput').value = s.url || '';
      $('csSubInput').value = s.subtitle_url || '';
      $('csRefererInput').value = s.referer || '';
      $('csUaInput').value = s.user_agent || '';
      $('csUrlInput').focus();
    };
    card.querySelector('[data-cs-act="download"]').onclick = async () => {
      try {
        await api('/api/custom-streams/download', { method: 'POST', body: JSON.stringify(s) });
        toast(`Download started: ${s.title}`, 'ok');
        loadDownloads();
      } catch (err) {
        toast(err.message, 'err');
      }
    };
    card.querySelector('[data-cs-act="remove"]').onclick = async () => {
      const data = await api('/api/custom-streams', {
        method: 'POST',
        body: JSON.stringify({ action: 'remove', id: s.id }),
      });
      state.customStreams = data.streams || [];
      if (state.csEditingId === s.id) resetCustomStreamForm();
      renderCustomStreams();
      toast('Stream removed', 'ok');
    };
    container.appendChild(card);
  });
}

async function loadSettings() {
  try {
    const data = await api('/api/settings');
    state.settings = data;
    const cfg = data.config;
    $('settingPlayer').value = cfg.default_player || 'auto';
    $('settingDownloadDir').value = cfg.download_dir || data.effective_download_dir || '';
    $('settingDefaultProvider').value = cfg.active_provider || 'moviebox';
    $('toggle4k').checked = !!cfg.fourkhdhub_enabled;
    $('toggleDramachi').checked = !!cfg.dramachi_enabled;
    $('toggleCircle').checked = !!cfg.bdix_circleftp_enabled;
    $('toggleDhaka').checked = !!cfg.bdix_dhakaflix_enabled;
    $('toggleAddons').checked = !!cfg.addons_enabled;

    const badges = $('detectedToolsBadges');
    const players = data.players || [];
    badges.innerHTML = [
      ...players.map((p) => `<span class="tool-badge ok">✓ ${esc(p.label)} Detected</span>`),
      players.length === 0 ? `<span class="tool-badge">No mpv/VLC detected</span>` : '',
      state.health?.has_ytdlp ? `<span class="tool-badge ok">✓ yt-dlp</span>` : `<span class="tool-badge">yt-dlp not found</span>`,
      state.health?.has_ffmpeg ? `<span class="tool-badge ok">✓ ffmpeg</span>` : `<span class="tool-badge">ffmpeg not found</span>`,
    ].join('');

    renderAddonsList(data.addons || []);
  } catch (err) {
    toast(err.message, 'err');
  }
}

function renderAddonsList(addons) {
  const list = $('addonsList');
  list.innerHTML = '';
  addons.forEach((a, idx) => {
    const row = document.createElement('div');
    row.className = 'addon-row';
    const isCore = a.name.toLowerCase() === 'cinemeta';
    row.innerHTML = `
      <div>
        <div style="font-weight:600;font-size:13px">${esc(a.name)} ${a.version ? `v${esc(a.version)}` : ''}</div>
        <div class="dl-meta">${esc(a.description || a.manifest_url)}</div>
      </div>
      <div class="btn-row">
        <button class="btn-secondary btn-sm" ${isCore ? 'disabled' : ''} data-toggle="${idx}">${a.enabled ? 'Enabled' : 'Disabled'}</button>
        ${isCore ? '' : `<button class="btn-ghost btn-sm" data-rm="${idx}">Remove</button>`}
      </div>
    `;
    const tBtn = row.querySelector('[data-toggle]');
    if (tBtn && !isCore) {
      tBtn.onclick = async () => {
        const res = await api('/api/addons', { method: 'POST', body: JSON.stringify({ action: 'toggle', index: idx }) });
        renderAddonsList(res.addons);
      };
    }
    const rBtn = row.querySelector('[data-rm]');
    if (rBtn) {
      rBtn.onclick = async () => {
        const res = await api('/api/addons', { method: 'POST', body: JSON.stringify({ action: 'remove', index: idx }) });
        renderAddonsList(res.addons);
      };
    }
    list.appendChild(row);
  });
}

const IN_APP_SITES = {
  hdplay4u: {
    home: 'https://hdplay4u.net/',
    search: (q) => `https://hdplay4u.net/?q=${encodeURIComponent(q)}`,
    label: 'HDPlay4u',
  },
  helloanime: {
    home: 'https://helloanime.in/',
    search: (q) => `https://helloanime.in/search?q=${encodeURIComponent(q)}`,
    label: 'HelloAnime',
  },
};

async function openSiteInApp(siteKey, query = '') {
  const cfg = IN_APP_SITES[siteKey];
  if (!cfg) return;
  const q = String(query || '').trim();
  const target = q ? cfg.search(q) : cfg.home;
  if (window.MovieBoxAndroid && typeof window.MovieBoxAndroid.openSite === 'function') {
    window.MovieBoxAndroid.openSite(target, cfg.label);
    return;
  }
  if (window.chrome?.webview) {
    window.chrome.webview.postMessage({ type: 'open_site', url: target });
    return;
  }
  try {
    await api('/api/system/open-url', {
      method: 'POST',
      body: JSON.stringify({ url: target }),
    });
    toast(q ? `Opened ${cfg.label} for "${q}" in browser` : `Opened ${cfg.label} in browser`, 'ok');
  } catch (err) {
    toast(err.message, 'err');
  }
}

function setupEvents() {
  document.querySelectorAll('.nav-item, .mobile-nav-btn').forEach((btn) => {
    btn.onclick = () => {
      closeMobileDrawer();
      if (btn.dataset.action && IN_APP_SITES[btn.dataset.action]) {
        openSiteInApp(btn.dataset.action, '');
      } else if (btn.dataset.view) {
        switchView(btn.dataset.view);
      }
    };
  });

  $('mobileMenuBtn')?.addEventListener('click', () => {
    $('appSidebar')?.classList.toggle('open');
    $('drawerBackdrop')?.classList.toggle('hidden');
  });
  $('drawerBackdrop')?.addEventListener('click', closeMobileDrawer);

  if ($('openHdPlayBtn')) {
    $('openHdPlayBtn').onclick = () => openSiteInApp('hdplay4u', $('globalSearchInput')?.value || '');
  }
  if ($('openHelloAnimeBtn')) {
    $('openHelloAnimeBtn').onclick = () => openSiteInApp('helloanime', $('globalSearchInput')?.value || '');
  }

  $('providerSelect').onchange = (e) => {
    state.provider = e.target.value;
    document.querySelectorAll('#searchProviderPills .pill').forEach((p) => {
      p.classList.toggle('active', p.dataset.provider === state.provider);
    });
  };

  document.querySelectorAll('#searchProviderPills .pill').forEach((pill) => {
    pill.onclick = () => {
      state.provider = pill.dataset.provider;
      if ($('providerSelect').querySelector(`option[value="${state.provider}"]`)) {
        $('providerSelect').value = state.provider;
      }
      document.querySelectorAll('#searchProviderPills .pill').forEach((p) => p.classList.toggle('active', p === pill));
      const q = $('globalSearchInput').value.trim();
      if (q) performSearch(q);
    };
  });

  document.querySelectorAll('#animeCategoryPills .pill').forEach((pill) => {
    pill.onclick = () => {
      state.animeCategory = pill.dataset.cat;
      state.animeQuery = '';
      $('animeSearchInput').value = '';
      $('animeSearchClearBtn').classList.add('hidden');
      document.querySelectorAll('#animeCategoryPills .pill').forEach((p) => p.classList.toggle('active', p === pill));
      loadAnime(false);
    };
  });

  $('animeRefreshBtn').onclick = () => loadAnime(false);
  $('animeLoadMore').onclick = () => {
    state.animePage += 1;
    loadAnime(true);
  };
  const runAnimeSearch = () => {
    const q = $('animeSearchInput').value.trim();
    state.animeQuery = q;
    $('animeSearchClearBtn').classList.toggle('hidden', !q);
    loadAnime(false);
  };
  $('animeSearchBtn').onclick = runAnimeSearch;
  $('animeSearchInput').onkeydown = (e) => {
    if (e.key === 'Enter') runAnimeSearch();
  };
  $('animeSearchClearBtn').onclick = () => {
    $('animeSearchInput').value = '';
    state.animeQuery = '';
    $('animeSearchClearBtn').classList.add('hidden');
    loadAnime(false);
  };

  document.querySelectorAll('#fmCategoryPills .pill').forEach((pill) => {
    pill.onclick = () => {
      state.fmCategory = pill.dataset.cat;
      state.fmQuery = '';
      $('fmSearchInput').value = '';
      $('fmSearchClearBtn').classList.add('hidden');
      document.querySelectorAll('#fmCategoryPills .pill').forEach((p) => p.classList.toggle('active', p === pill));
      loadFullMovies(false);
    };
  });
  $('fmRefreshBtn').onclick = () => loadFullMovies(false);
  $('fmLoadMore').onclick = () => {
    state.fmPage += 1;
    loadFullMovies(true);
  };
  const runFmSearch = () => {
    const q = $('fmSearchInput').value.trim();
    state.fmQuery = q;
    $('fmSearchClearBtn').classList.toggle('hidden', !q);
    loadFullMovies(false);
  };
  $('fmSearchBtn').onclick = runFmSearch;
  $('fmSearchInput').onkeydown = (e) => {
    if (e.key === 'Enter') runFmSearch();
  };
  $('fmSearchClearBtn').onclick = () => {
    $('fmSearchInput').value = '';
    state.fmQuery = '';
    $('fmSearchClearBtn').classList.add('hidden');
    loadFullMovies(false);
  };

  document.querySelectorAll('#presetPills .pill').forEach((pill) => {
    pill.onclick = () => {
      state.discoverPreset = pill.dataset.preset;
      document.querySelectorAll('#presetPills .pill').forEach((p) => p.classList.toggle('active', p === pill));
      loadDiscover(false);
    };
  });

  $('discoverLoadMore').onclick = () => {
    state.discoverPage += 1;
    loadDiscover(true);
  };

  const searchInput = $('globalSearchInput');
  let suggestTimer = null;
  searchInput.oninput = () => {
    const q = searchInput.value.trim();
    $('searchClearBtn').classList.toggle('hidden', !q);
    clearTimeout(suggestTimer);
    if (!q || state.provider !== 'moviebox') {
      $('suggestionsBox').classList.add('hidden');
      return;
    }
    suggestTimer = setTimeout(async () => {
      try {
        const data = await api(`/api/suggest?q=${encodeURIComponent(q)}`);
        const box = $('suggestionsBox');
        if (!data.suggestions || data.suggestions.length === 0) {
          box.classList.add('hidden');
          return;
        }
        box.innerHTML = data.suggestions.map((s) => `<div class="suggestion-item">${esc(s)}</div>`).join('');
        box.classList.remove('hidden');
        box.querySelectorAll('.suggestion-item').forEach((el) => {
          el.onclick = () => {
            searchInput.value = el.textContent;
            performSearch(el.textContent);
          };
        });
      } catch {}
    }, 240);
  };

  searchInput.onkeydown = (e) => {
    if (e.key === 'Enter') performSearch(searchInput.value);
    if (e.key === 'Escape') $('suggestionsBox').classList.add('hidden');
  };
  $('globalSearchBtn').onclick = () => performSearch(searchInput.value);
  $('searchClearBtn').onclick = () => {
    searchInput.value = '';
    $('searchClearBtn').classList.add('hidden');
    $('suggestionsBox').classList.add('hidden');
  };

  $('closeModalBtn').onclick = () => $('detailsModal').classList.add('hidden');
  $('detailsModal').onclick = (e) => {
    if (e.target === $('detailsModal')) $('detailsModal').classList.add('hidden');
  };

  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') {
      $('detailsModal').classList.add('hidden');
      $('suggestionsBox').classList.add('hidden');
    } else if (e.key === '/' && document.activeElement.tagName !== 'INPUT') {
      e.preventDefault();
      searchInput.focus();
    }
  });

  document.querySelectorAll('#libraryTabs .pill').forEach((pill) => {
    pill.onclick = () => {
      state.libraryTab = pill.dataset.tab;
      document.querySelectorAll('#libraryTabs .pill').forEach((p) => p.classList.toggle('active', p === pill));
      renderLibraryTab();
    };
  });
  $('clearHistoryBtn').onclick = async () => {
    await api('/api/history/action', { method: 'POST', body: JSON.stringify({ action: 'clear' }) });
    toast('Watch history cleared', 'ok');
    loadLibrary();
  };

  $('dlOpenFolderBtn').onclick = () => api('/api/system/open-folder', { method: 'POST', body: '{}' });
  $('dlClearBtn').onclick = async () => {
    await api('/api/downloads/action', { method: 'POST', body: JSON.stringify({ action: 'clear' }) });
    loadDownloads();
  };

  $('tvReloadBtn').onclick = () => loadTvChannels(true);
  $('tvFilterInput').oninput = () => {
    state.tvLimit = 180;
    renderTvView();
  };
  $('tvLoadMoreBtn').onclick = () => {
    state.tvLimit += 180;
    renderTvView();
  };
  $('tvAddPlaylistBtn').onclick = async () => {
    const src = $('tvPlaylistInput').value.trim();
    if (!src) return;
    $('tvPlaylistInput').value = '';
    const data = await api('/api/tv/playlists', {
      method: 'POST',
      body: JSON.stringify({ action: 'add', source: src }),
    });
    state.tvPlaylists = data.playlists;
    state.tvChannels = data.channels;
    renderTvView();
    toast('Playlist added', 'ok');
  };

  $('quickStreamBtn').onclick = () => {
    switchView('streams');
    setTimeout(() => $('csUrlInput').focus(), 50);
  };
  $('csFilterInput').oninput = renderCustomStreams;
  $('csCancelEditBtn').onclick = resetCustomStreamForm;
  $('csPlayNowBtn').onclick = async () => {
    const form = readCustomStreamForm();
    if (!form.url) return toast('Enter a stream URL first', 'err');
    try {
      const res = await api('/api/custom-streams/play', { method: 'POST', body: JSON.stringify(form) });
      handlePlayResponse(res);
    } catch (err) {
      toast(err.message, 'err');
    }
  };
  $('csSaveBtn').onclick = async () => {
    const form = readCustomStreamForm();
    if (!form.url) return toast('Enter a stream URL first', 'err');
    try {
      const action = state.csEditingId ? 'update' : 'add';
      const data = await api('/api/custom-streams', {
        method: 'POST',
        body: JSON.stringify({ action, id: state.csEditingId, ...form }),
      });
      state.customStreams = data.streams || [];
      toast(state.csEditingId ? 'Stream link updated' : 'Stream link saved', 'ok');
      resetCustomStreamForm();
      renderCustomStreams();
    } catch (err) {
      toast(err.message, 'err');
    }
  };
  $('csDownloadBtn').onclick = async () => {
    const form = readCustomStreamForm();
    if (!form.url) return toast('Enter a stream URL first', 'err');
    try {
      await api('/api/custom-streams/download', { method: 'POST', body: JSON.stringify(form) });
      toast('Download started', 'ok');
      loadDownloads();
    } catch (err) {
      toast(err.message, 'err');
    }
  };

  $('openDownloadDirBtn').onclick = () => api('/api/system/open-folder', {
    method: 'POST',
    body: JSON.stringify({ path: $('settingDownloadDir').value }),
  });

  $('browseFolderBtn').onclick = () => {
    if (window.chrome?.webview) {
      window.chrome.webview.postMessage({ type: 'browse_folder', current: $('settingDownloadDir').value });
    } else {
      toast('Enter folder path manually in browser mode', 'info');
    }
  };

  if (window.chrome?.webview) {
    window.chrome.webview.addEventListener('message', (ev) => {
      const msg = ev.data;
      if (msg && msg.type === 'folder_selected' && msg.path) {
        $('settingDownloadDir').value = msg.path;
      }
    });
  }

  $('saveSettingsBtn').onclick = async () => {
    try {
      await api('/api/settings', {
        method: 'POST',
        body: JSON.stringify({
          default_player: $('settingPlayer').value === 'auto' ? null : $('settingPlayer').value,
          download_dir: $('settingDownloadDir').value.trim() || null,
          active_provider: $('settingDefaultProvider').value,
          fourkhdhub_enabled: $('toggle4k').checked,
          dramachi_enabled: $('toggleDramachi').checked,
          bdix_circleftp_enabled: $('toggleCircle').checked,
          bdix_dhakaflix_enabled: $('toggleDhaka').checked,
          addons_enabled: $('toggleAddons').checked,
        }),
      });
      toast('Preferences saved', 'ok');
      initHealth();
    } catch (err) {
      toast(err.message, 'err');
    }
  };

  $('clearCacheBtn').onclick = async () => {
    await api('/api/cache/clear', { method: 'POST', body: '{}' });
    toast('Disk cache cleared', 'ok');
  };

  $('installAddonBtn').onclick = async () => {
    const url = $('addonUrlInput').value.trim();
    if (!url) return;
    try {
      const data = await api('/api/addons', {
        method: 'POST',
        body: JSON.stringify({ action: 'install', url }),
      });
      $('addonUrlInput').value = '';
      renderAddonsList(data.addons);
      toast('Addon installed', 'ok');
    } catch (err) {
      toast(err.message, 'err');
    }
  };
}

async function boot() {
  setupEvents();
  await initHealth();
  await loadDiscover(false);
  loadDownloads();
  state.dlPollTimer = setInterval(loadDownloads, 1200);
}

boot();
