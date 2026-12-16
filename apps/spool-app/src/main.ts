import '@fontsource-variable/geist';
import '@fontsource-variable/geist-mono';
import { mount } from 'svelte';
import './styles/theme.css';
import App from './App.svelte';

mount(App, { target: document.getElementById('app')! });
