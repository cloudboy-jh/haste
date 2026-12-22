const menu = document.querySelector('.menu');
function showMenu(open) {
  menu.setAttribute('aria-expanded', String(open));
  document.querySelector('#nav').classList.toggle('open', open);
}
menu.addEventListener('click', () => showMenu(menu.getAttribute('aria-expanded') !== 'true'));
document.addEventListener('click', event => {
  if (!menu.contains(event.target)) showMenu(false);
});
document.addEventListener('keydown', event => {
  if (event.key === 'Escape' && menu.getAttribute('aria-expanded') === 'true') {
    showMenu(false);
    menu.focus();
  }
});

const motion = document.querySelector('.motion');
motion.addEventListener('click', () => {
  const paused = document.documentElement.classList.toggle('still');
  motion.title = paused ? 'Resume motion' : 'Pause motion';
  motion.setAttribute('aria-label', motion.title);
});

// The simulated voice matrix uses the same dot spacing at every amplitude.
for (const matrix of document.querySelectorAll('.matrix')) {
  matrix.setAttribute('aria-hidden', 'true');
  for (let i = 0; i < 31; i++) {
    const col = document.createElement('i');
    const wave = Math.sin(i * .37) ** 2 * (.64 + .36 * Math.cos(i * .55));
    col.style.setProperty('--peak', Math.round(wave * 4));
    col.style.animationDelay = `${-i * .093}s`;
    matrix.append(col);
  }
}

const commands = {
  tab: ['Haste, open one new tab in Brave.', 'Haste Tabs opens a new tab. Your current tab stays selected.'],
  dictate: ['Add a local development server', 'Haste types into the commit message field. Nothing is submitted.'],
  music: ['Haste, pause Spotify.', 'Playback pauses without bringing Spotify to the front.'],
  split: ['Haste, split Brave right.', 'Brave moves to the right half of the screen. Your editor keeps focus.']
};
const desktop = document.querySelector('.desktop');
const buttons = document.querySelectorAll('[data-sample]');
function play(sample) {
  const [phrase, result] = commands[sample];
  desktop.dataset.mode = sample;
  document.querySelector('#phrase').textContent = `“${phrase}”`;
  document.querySelector('#result').textContent = result;
  for (const button of buttons) button.setAttribute('aria-pressed', String(button.dataset.sample === sample));
  for (const animation of desktop.getAnimations({ subtree: true })) {
    if (animation.effect.getTiming().iterations !== Infinity) animation.currentTime = 0;
  }
}
for (const button of buttons) button.addEventListener('click', () => play(button.dataset.sample));
document.querySelector('.utterance button').addEventListener('click', () => play(desktop.dataset.mode));
const observer = new IntersectionObserver(entries => {
  for (const entry of entries) entry.target.classList.toggle('visible', entry.isIntersecting);
});
for (const element of document.querySelectorAll('.desktop, .devices, .scene')) observer.observe(element);
