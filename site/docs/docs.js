const search = document.querySelector('input');
const toggle = document.querySelector('#toggle');
const nav = document.querySelector('nav');
const topics = [...nav.querySelectorAll('a')].map(link => {
  const section = document.querySelector(link.hash);
  return { link, section, text: `${link.textContent} ${section.textContent}`.toLowerCase() };
});

function expand(open) {
  toggle.setAttribute('aria-expanded', String(open));
  nav.classList.toggle('open', open);
}
function filter() {
  const words = search.value.trim().toLowerCase().split(/\s+/);
  let count = 0;
  for (const { link, text } of topics) {
    link.hidden = !words.every(word => text.includes(word));
    if (!link.hidden) count++;
  }
  for (const group of nav.querySelectorAll('div')) group.hidden = !group.querySelector('a:not([hidden])');
  document.querySelector('#matches').textContent = !words[0] ? '' : count ? `${count} matching guide${count === 1 ? '' : 's'}` : 'No guides found. Try “voice” or “tabs”.';
}
function closeSearch() {
  search.value = '';
  filter();
  search.blur();
  expand(false);
}
toggle.addEventListener('click', () => expand(!nav.classList.contains('open')));
search.addEventListener('focus', () => expand(true));
search.addEventListener('input', () => { expand(true); filter(); });
nav.addEventListener('click', event => {
  if (event.target.closest('a')) closeSearch();
});
document.addEventListener('keydown', event => {
  if (event.key === '/' && event.target !== search && !event.metaKey && !event.ctrlKey && !event.altKey) {
    event.preventDefault();
    search.focus();
  } else if (event.key === 'Escape') {
    closeSearch();
  } else if (event.key === 'Enter' && event.target === search) {
    nav.querySelector('a:not([hidden])')?.click();
  }
});

function highlight() {
  const visible = topics.findLast(({ section }) => section.getBoundingClientRect().top <= 180) ?? topics[0];
  for (const { link } of topics) {
    if (link === visible.link) link.setAttribute('aria-current', 'location');
    else link.removeAttribute('aria-current');
  }
}
const observer = new IntersectionObserver(highlight, { rootMargin: '-180px 0px 0px' });
for (const { section } of topics) observer.observe(section);

for (const example of document.querySelectorAll('.example')) {
  const button = document.createElement('button');
  button.textContent = 'Copy';
  let timer;
  button.addEventListener('click', async () => {
    const code = example.querySelector('code');
    try {
      await navigator.clipboard.writeText(code.textContent);
      button.textContent = 'Copied';
    } catch {
      window.getSelection().selectAllChildren(code);
      button.textContent = 'Selected';
    }
    clearTimeout(timer);
    timer = setTimeout(() => button.textContent = 'Copy', 1800);
  });
  example.append(button);
}

const response = document.querySelector('.response');
const phrases = document.querySelectorAll('.compare button');
for (const button of phrases) button.addEventListener('click', () => {
  const command = button === phrases[1];
  for (const phrase of phrases) phrase.setAttribute('aria-pressed', String(phrase === button));
  response.classList.toggle('app', command);
  response.classList.add('run');
  response.querySelector('span').textContent = command ? 'App control' : 'Draft';
  response.querySelector('strong').textContent = command ? 'Spotify opened' : 'Open Spotify';
  for (const animation of response.getAnimations({ subtree: true })) animation.currentTime = 0;
});
