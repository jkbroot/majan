#!/usr/bin/env python3
"""Seed the Majan demo store through the public HTTP API.

Builds a realistic Arabic demo shop (coffee, dates, perfume and incense,
chocolate, gifts) on an empty Majan install and exercises as many features as
possible: the store template, translations, interfaces, field groups and
conditions, encrypted fields, archive, versioning, search, workflow, layouts,
singletons, files with focal points, revisions, comments, flows (manual,
scheduled, script), dashboards, saved views, content folders, an app panel,
API keys, share links and an OIDC client.

Usage:
    MAJAN_ADMIN_PASSWORD=... python3 docs/demo/seed.py \
        --url http://localhost:8080 --email admin@example.com \
        --out ~/majan-demo-accounts.txt

The admin password is read from the environment only. Generated passwords
and tokens are written to the --out file (mode 600) and never printed.
Every person in the data is fictional. It runs only on a fresh install (no
collections yet); when the collection `branches` exists it exits without
changes.
"""
import argparse
import json
import os
import random
import secrets
import struct
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
import zlib
from datetime import datetime, timedelta, timezone
from decimal import Decimal

RNG = random.Random(20261208)
SAR = 'ر.س'


class SeedError(Exception):
    pass


class Api:
    def __init__(self, base):
        self.base = base.rstrip('/') + '/api/v1'
        self.token = None

    def raw(self, method, path, data=None, headers=None, token=None, query=None):
        url = self.base + path + ('?' + urllib.parse.urlencode(query) if query else '')
        h = {'accept': 'application/json', **(headers or {})}
        tok = token if token is not None else self.token
        if tok:
            h['Authorization'] = 'Bearer ' + tok
        for attempt in range(5):
            req = urllib.request.Request(url, method=method, data=data, headers=h)
            try:
                with urllib.request.urlopen(req, timeout=300) as r:
                    status, body = r.status, r.read()
            except urllib.error.HTTPError as e:
                status, body = e.code, e.read()
            if status == 429 and attempt < 4:
                time.sleep(5 * (attempt + 1))
                continue
            break
        try:
            out = json.loads(body) if body else None
        except ValueError:
            out = {'message': body[:200].decode(errors='replace')}
        return status, out

    def call(self, method, path, body=None, token=None, query=None, expect=(200, 201, 202, 204), headers=None):
        """A JSON call that must succeed; errors name the route, never the body sent."""
        data = None if body is None else json.dumps(body).encode()
        s, o = self.raw(method, path, data, {'content-type': 'application/json', **(headers or {})}, token, query)
        if s not in expect:
            msg = o.get('message') if isinstance(o, dict) else o
            raise SeedError(f'{method} {path} -> {s}: {msg}')
        return o

    def upload(self, path, name, ctype, content, fields=None):
        bd = 'majan' + secrets.token_hex(8)
        parts = []
        for k, v in (fields or {}).items():
            parts.append(f'--{bd}\r\nContent-Disposition: form-data; name="{k}"\r\n\r\n{v}\r\n'.encode())
        parts.append(f'--{bd}\r\nContent-Disposition: form-data; name="file"; filename="{name}"\r\n'
                     f'Content-Type: {ctype}\r\n\r\n'.encode() + content + b'\r\n')
        parts.append(f'--{bd}--\r\n'.encode())
        s, o = self.raw('POST', path, b''.join(parts), {'content-type': f'multipart/form-data; boundary={bd}'})
        if s not in (200, 201):
            raise SeedError(f'POST {path} (upload) -> {s}: {(o or {}).get("message")}')
        return o


SKIPPED = []


def step(msg):
    print(msg, flush=True)


def soft(label, fn):
    """Runs an optional part; a refusal is reported and the seed goes on."""
    try:
        return fn()
    except SeedError as e:
        SKIPPED.append(f'{label}: {e}')
        print(f'skipped: {label}: {e}', flush=True)
        return None


def tr(ar, en):
    return {'ar': ar, 'en': en}


def png(rgb, w=480, h=360):
    """A product backdrop PNG: a soft vertical gradient in the product colour
    with a lit disc and its shadow, built with zlib and struct only."""
    def mix(c, k):
        # k > 0 lightens toward white, k < 0 darkens toward black.
        return tuple(round(x + (255 - x) * k) if k > 0 else round(x * (1 + k)) for x in c)

    def chunk(t, d):
        return struct.pack('>I', len(d)) + t + d + struct.pack('>I', zlib.crc32(t + d) & 0xffffffff)

    cx, cy, r = w / 2, h * 0.46, h * 0.26
    sy, srx, sry = h * 0.78, r * 0.9, r * 0.16
    disc_top, disc_bottom = mix(rgb, 0.45), mix(rgb, 0.12)
    rows = bytearray()
    for y in range(h):
        bg = mix(rgb, 0.22 - 0.4 * y / h)
        rows.append(0)
        for x in range(w):
            c = bg
            e = ((x - cx) / srx) ** 2 + ((y - sy) / sry) ** 2
            if e < 1:
                c = mix(c, -0.35 * (1 - e))
            d = ((x - cx) ** 2 + (y - cy) ** 2) ** 0.5 - r
            if d < 1:
                t = (y - (cy - r)) / (2 * r)
                disc = tuple(round(a + (b - a) * t) for a, b in zip(disc_top, disc_bottom))
                k = min(1.0, 1 - d) if d > 0 else 1.0
                c = tuple(round(u + (v - u) * k) for u, v in zip(c, disc))
            rows += bytes(c)
    return (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 2, 0, 0, 0))
            + chunk(b'IDAT', zlib.compress(bytes(rows), 9)) + chunk(b'IEND', b''))


def doc(*paragraphs, heading=None):
    """A small Tiptap document for rich_text fields."""
    content = []
    if heading:
        content.append({'type': 'heading', 'attrs': {'level': 2}, 'content': [{'type': 'text', 'text': heading}]})
    for p in paragraphs:
        content.append({'type': 'paragraph', 'content': [{'type': 'text', 'text': p}]})
    return {'type': 'doc', 'content': content}


def field_meta(api, collection, field):
    c = api.call('GET', f'/admin/collections/{collection}')['data']
    for f in c['fields']:
        if f['name'] == field:
            return dict(f.get('meta') or {})
    raise SeedError(f'no field {collection}.{field}')


def patch_field_meta(api, collection, field, **changes):
    meta = field_meta(api, collection, field)
    meta.update(changes)
    return api.call('PATCH', f'/admin/collections/{collection}/fields/{field}', {'meta': meta})


def patch_collection_meta(api, collection, **changes):
    meta = dict(api.call('GET', f'/admin/collections/{collection}')['data'].get('meta') or {})
    meta.update(changes)
    return api.call('PATCH', f'/admin/collections/{collection}', {'meta': meta})


def add_field(api, collection, f):
    return api.call('POST', f'/admin/collections/{collection}/fields', f)


def labels(ar, en):
    return {'labels': tr(ar, en)}


# ---------------------------------------------------------------------------
# Catalog data (fictional shop, Arabic first).

CATEGORIES = [
    # slug, ar, en, color, icon
    ('coffee', 'القهوة', 'Coffee', '#7c4a2d', 'coffee'),
    ('dates', 'التمور', 'Dates', '#b45309', 'sun'),
    ('perfume', 'العطور والبخور', 'Perfume and incense', '#7c3aed', 'moon'),
    ('chocolate', 'الشوكولاتة', 'Chocolate', '#5b3a29', 'heart'),
    ('gifts', 'الهدايا', 'Gifts', '#0f7a63', 'gift'),
]

TAGS = [
    ('best_seller', 'الأكثر مبيعاً', 'Best seller'),
    ('new', 'جديد', 'New'),
    ('organic', 'عضوي', 'Organic'),
    ('gift_ready', 'هدية مثالية', 'Perfect gift'),
    ('local', 'صنع محلي', 'Locally made'),
    ('ramadan', 'رمضان', 'Ramadan'),
]

# category slug, ar, en, price, stock, rating, tags, featured, sale price, colour
PRODUCTS = [
    ('coffee', 'قهوة خولانية مختصة', 'Khawlani specialty coffee', 89, 120, 5, ['best_seller', 'local'], True, None, (122, 74, 45)),
    ('coffee', 'قهوة عربية بالهيل', 'Arabic coffee with cardamom', 55, 200, 5, ['best_seller', 'ramadan'], True, 49, (150, 98, 60)),
    ('coffee', 'بن إثيوبي يرغاتشيفي', 'Ethiopian Yirgacheffe beans', 72, 64, 4, ['new'], False, None, (96, 60, 38)),
    ('coffee', 'قهوة كولومبية داكنة', 'Colombian dark roast', 64, 3, 4, [], False, None, (70, 44, 30)),
    ('coffee', 'دلة قهوة نحاسية', 'Copper coffee pot (dallah)', 145, 18, 4, ['gift_ready'], False, None, (184, 115, 51)),
    ('dates', 'تمر سكري القصيم', 'Qassim Sukkari dates', 48, 300, 5, ['best_seller', 'local', 'ramadan'], True, None, (176, 120, 52)),
    ('dates', 'تمر عجوة المدينة', 'Madinah Ajwa dates', 95, 150, 5, ['local', 'ramadan'], True, 85, (60, 35, 25)),
    ('dates', 'تمر مجدول فاخر', 'Premium Medjool dates', 78, 90, 4, ['organic'], False, None, (110, 62, 33)),
    ('dates', 'تمر خلاص الأحساء', 'Al-Ahsa Khalas dates', 42, 4, 4, ['local'], False, None, (150, 92, 40)),
    ('dates', 'معمول بالتمر', 'Date maamoul', 36, 140, 4, ['new', 'ramadan'], False, None, (214, 170, 110)),
    ('perfume', 'دهن عود كمبودي', 'Cambodian oud oil', 380, 25, 5, ['best_seller', 'gift_ready'], True, None, (88, 48, 96)),
    ('perfume', 'بخور معطر ملكي', 'Royal scented bakhoor', 120, 80, 4, ['local'], False, 99, (120, 70, 130)),
    ('perfume', 'مسك الطهارة', 'White musk', 45, 210, 4, [], False, None, (230, 225, 240)),
    ('perfume', 'عطر ورد طائفي', 'Taif rose perfume', 260, 2, 5, ['local', 'gift_ready'], True, None, (200, 60, 100)),
    ('perfume', 'مبخرة كهربائية', 'Electric incense burner', 99, 35, 3, ['new'], False, None, (60, 60, 70)),
    ('chocolate', 'شوكولاتة بالتمر واللوز', 'Date and almond chocolate', 68, 110, 5, ['best_seller', 'local'], True, None, (90, 50, 30)),
    ('chocolate', 'شوكولاتة داكنة ٧٠٪', 'Dark chocolate 70%', 39, 160, 4, ['organic'], False, None, (50, 30, 20)),
    ('chocolate', 'كرات شوكولاتة بالهيل', 'Cardamom chocolate truffles', 54, 75, 4, ['new'], False, 45, (130, 85, 50)),
    ('chocolate', 'شوكولاتة بالحليب والفستق', 'Pistachio milk chocolate', 58, 5, 4, [], False, None, (150, 170, 90)),
    ('chocolate', 'علبة شوكولاتة رمضان', 'Ramadan chocolate box', 120, 60, 5, ['ramadan', 'gift_ready'], False, None, (160, 30, 50)),
    ('gifts', 'صندوق ضيافة فاخر', 'Deluxe hospitality box', 299, 30, 5, ['gift_ready', 'best_seller'], True, 259, (15, 122, 99)),
    ('gifts', 'سلة هدايا العيد', 'Eid gift basket', 220, 22, 5, ['gift_ready', 'ramadan'], False, None, (212, 160, 40)),
    ('gifts', 'طقم فناجين مذهبة', 'Gilded cup set', 135, 40, 4, ['gift_ready'], False, None, (220, 190, 120)),
    ('gifts', 'بطاقة هدية ١٠٠ ريال', 'Gift card 100 SAR', 100, 999, 5, ['gift_ready'], False, None, (30, 90, 160)),
    ('gifts', 'صندوق تمور وقهوة', 'Dates and coffee box', 165, 1, 5, ['local', 'gift_ready'], False, None, (100, 70, 40)),
]

CITIES = [
    # ar, en, lat, lng, weight
    ('الرياض', 'Riyadh', 24.7136, 46.6753, 34),
    ('جدة', 'Jeddah', 21.4858, 39.1925, 24),
    ('الدمام', 'Dammam', 26.4207, 50.0888, 14),
    ('مكة المكرمة', 'Makkah', 21.3891, 39.8579, 11),
    ('المدينة المنورة', 'Madinah', 24.5247, 39.5692, 9),
    ('أبها', 'Abha', 18.2164, 42.5053, 8),
]

BRANCHES = [
    ('فرع العليا', 'Olaya branch', 'الرياض', 24.6957, 46.6850, '+966112345601'),
    ('فرع التحلية', 'Tahlia branch', 'جدة', 21.5452, 39.1683, '+966122345602'),
    ('فرع الكورنيش', 'Corniche branch', 'الدمام', 26.4440, 50.1060, '+966132345603'),
    ('فرع العزيزية', 'Aziziyah branch', 'مكة المكرمة', 21.4000, 39.8800, '+966122345604'),
    ('فرع قباء', 'Quba branch', 'المدينة المنورة', 24.4400, 39.6170, '+966142345605'),
    ('فرع السودة', 'Al Soudah branch', 'أبها', 18.2700, 42.3700, '+966172345606'),
]

CUSTOMERS = [
    ('سارة العتيبي', 'sara.alotaibi@showcase.test', '+966500000101'),
    ('محمد القحطاني', 'mohammed.alqahtani@showcase.test', '+966500000102'),
    ('نورة الشهري', 'noura.alshehri@showcase.test', '+966500000103'),
    ('عبدالله الحربي', 'abdullah.alharbi@showcase.test', '+966500000104'),
    ('ريم الزهراني', 'reem.alzahrani@showcase.test', '+966500000105'),
    ('فيصل الدوسري', 'faisal.aldosari@showcase.test', '+966500000106'),
    ('هند المطيري', 'hind.almutairi@showcase.test', '+966500000107'),
    ('خالد الغامدي', 'khalid.alghamdi@showcase.test', '+966500000108'),
]

ORDER_STATES = [
    ('new', 'جديد', 'New', '#2563eb'),
    ('confirmed', 'مؤكد', 'Confirmed', '#7c3aed'),
    ('shipped', 'تم الشحن', 'Shipped', '#d97706'),
    ('delivered', 'تم التسليم', 'Delivered', '#16a34a'),
    ('cancelled', 'ملغى', 'Cancelled', '#dc2626'),
]


# ---------------------------------------------------------------------------
# Steps.

def apply_template(api, st):
    out = api.call('POST', '/admin/templates/store/apply')
    step('template store applied')
    access = api.call('GET', '/admin/access')['data']
    st['access'] = access
    app_roles = {r['name'] for r in access.get('roles', {}).get('app', [])}
    if 'customer' not in app_roles:
        api.call('PUT', '/admin/access/roles', {'scope': 'app', 'name': 'customer'})
        step('app role customer created')
    return out


def settings(api, st):
    cur = api.call('GET', '/admin/settings')['data'].get('settings') or {}
    cur.update({'project_name': 'متجر مَجان التجريبي', 'locales': ['ar', 'en'], 'default_locale': 'ar'})
    api.call('PUT', '/admin/settings', cur)
    step('settings: project name and content languages ar, en')


def model(api, st):
    # Tags.
    api.call('POST', '/admin/collections', {
        'name': 'tags', 'labels': tr('الوسوم', 'Tags'), 'icon': 'tag',
        'meta': {'display_template': '{{name}}'},
        'fields': [
            {'name': 'name', 'type': 'string', 'nullable': True, 'translations': {'required': ['ar']},
             'meta': {'interface': 'input', **labels('الاسم', 'Name'), 'sort': 1}},
            {'name': 'key', 'type': 'string', 'unique': True, 'rules': {'pattern': '[a-z0-9_]+'},
             'meta': {'interface': 'input', **labels('المفتاح', 'Key'), 'sort': 2}},
        ]})
    add_field(api, 'products', {'name': 'tags', 'type': 'alias',
                                'relation': {'kind': 'm2m', 'collection': 'tags', 'reverse': 'products'},
                                'meta': {'interface': 'm2m', **labels('الوسوم', 'Tags'),
                                         'options': {'display_fields': ['name']}}})
    step('model: tags collection and products.tags (m2m)')

    # Categories: sort, colour, icon.
    add_field(api, 'categories', {'name': 'sort', 'type': 'integer', 'nullable': True,
                                  'meta': {'interface': 'input', **labels('الترتيب', 'Order'), 'hidden': True, 'sort': 3}})
    add_field(api, 'categories', {'name': 'color', 'type': 'string', 'nullable': True,
                                  'meta': {'interface': 'color', **labels('اللون', 'Color'), 'width': 'half', 'sort': 4,
                                           'options': {'presets': [c[3] for c in CATEGORIES]}}})
    add_field(api, 'categories', {'name': 'icon', 'type': 'string', 'nullable': True,
                                  'meta': {'interface': 'icon', **labels('الأيقونة', 'Icon'), 'width': 'half', 'sort': 5}})
    patch_collection_meta(api, 'categories', sort='sort', display_template='{{name}}')
    step('model: categories sort, color, icon')

    # Products.
    P = 'products'
    patch_collection_meta(api, P, groups=[
        {'key': 'basics', 'kind': 'tab', 'labels': tr('الأساسيات', 'Basics')},
        {'key': 'pricing', 'kind': 'tab', 'labels': tr('السعر والمخزون', 'Pricing and stock')},
        {'key': 'content_tab', 'kind': 'tab', 'labels': tr('المحتوى', 'Content')},
    ])
    new_fields = [
        {'name': 'rating', 'type': 'integer', 'nullable': True, 'rules': {'min': 0, 'max': 5},
         'meta': {'interface': 'rating', **labels('التقييم', 'Rating'), 'width': 'half', 'group': 'basics', 'sort': 10}},
        {'name': 'featured', 'type': 'boolean', 'default': False,
         'meta': {'interface': 'toggle', **labels('مميز', 'Featured'), 'width': 'half', 'group': 'basics', 'sort': 11}},
        {'name': 'highlights', 'type': 'json', 'nullable': True,
         'meta': {'interface': 'tags', **labels('أبرز المزايا', 'Highlights'), 'group': 'basics', 'sort': 12,
                  'options': {'presets': ['تحميص طازج', 'شحن سريع', 'تغليف هدية', 'منتج سعودي']}}},
        {'name': 'archived', 'type': 'boolean', 'default': False,
         'meta': {'interface': 'toggle', **labels('مؤرشف', 'Archived'), 'width': 'half', 'group': 'basics', 'sort': 13}},
        {'name': 'on_sale', 'type': 'boolean', 'default': False,
         'meta': {'interface': 'toggle', **labels('عليه تخفيض', 'On sale'), 'width': 'half', 'group': 'pricing', 'sort': 20}},
        {'name': 'sale_price', 'type': 'decimal', 'nullable': True, 'rules': {'min': 0},
         'meta': {'interface': 'input', **labels('سعر التخفيض', 'Sale price'), 'width': 'half', 'group': 'pricing', 'sort': 21,
                  'options': {'suffix': SAR},
                  'conditions': [
                      {'when': {'field': 'on_sale', 'op': 'neq', 'value': True}, 'hidden': True},
                      {'when': {'field': 'on_sale', 'op': 'eq', 'value': True}, 'required': True}]}},
        {'name': 'details', 'type': 'json', 'nullable': True,
         'meta': {'interface': 'rich_text', **labels('التفاصيل', 'Details'), 'group': 'content_tab', 'sort': 30}},
    ]
    for f in new_fields:
        add_field(api, P, f)
    groups = {'name': 'basics', 'category': 'basics', 'image': 'basics', 'status': 'basics',
              'price': 'pricing', 'stock': 'pricing', 'description': 'content_tab'}
    for name, g in groups.items():
        changes = {'group': g}
        if name in ('category',):
            changes['options'] = {'display_fields': ['name']}
        if name == 'price':
            changes['options'] = {'suffix': SAR}
        patch_field_meta(api, P, name, **changes)
    patch_field_meta(api, P, 'tags', group='basics')
    patch_collection_meta(api, P,
                          display_template='{{name}}',
                          archive={'field': 'archived', 'value': True, 'unarchive': False},
                          search={'language': 'arabic'},
                          layout={'type': 'cards', 'title': 'name', 'subtitle': 'price', 'image': 'image'},
                          versioning=True)
    step('model: products fields, tabs, conditions, archive, search, cards, versioning')

    # Orders.
    O = 'orders'
    api.call('PATCH', f'/admin/collections/{O}/fields/status', {
        'rules': {'choices': [s[0] for s in ORDER_STATES]}, 'default': 'new',
        'meta': {**field_meta(api, O, 'status'), 'options': {'choice_labels': {s[0]: tr(s[1], s[2]) for s in ORDER_STATES}}}})
    city_choices = [c[0] for c in CITIES]
    for f in [
        {'name': 'ordered_at', 'type': 'date_time', 'nullable': True,
         'meta': {'interface': 'datetime', **labels('تاريخ الطلب', 'Ordered at'), 'width': 'half', 'sort': 5}},
        {'name': 'total', 'type': 'decimal', 'nullable': True, 'rules': {'min': 0},
         'meta': {'interface': 'input', **labels('الإجمالي', 'Total'), 'width': 'half', 'sort': 6, 'options': {'suffix': SAR}}},
        {'name': 'city', 'type': 'string', 'nullable': True, 'rules': {'choices': city_choices},
         'meta': {'interface': 'select', **labels('المدينة', 'City'), 'width': 'half', 'sort': 7,
                  'options': {'choice_labels': {c[0]: tr(c[0], c[1]) for c in CITIES}}}},
        {'name': 'location', 'type': 'json', 'nullable': True,
         'meta': {'interface': 'geo_point', **labels('موقع التوصيل', 'Delivery location'), 'sort': 8}},
        {'name': 'is_gift', 'type': 'boolean', 'default': False,
         'meta': {'interface': 'toggle', **labels('هدية', 'Gift'), 'width': 'half', 'sort': 9}},
        {'name': 'gift_message', 'type': 'text', 'nullable': True,
         'meta': {'interface': 'textarea', **labels('رسالة الهدية', 'Gift message'), 'sort': 10,
                  'conditions': [{'when': {'field': 'is_gift', 'op': 'neq', 'value': True}, 'hidden': True}]}},
    ]:
        add_field(api, O, f)
    patch_collection_meta(api, O, display_template='#{{id}} · {{city}}', sort_field='-ordered_at', workflow={
        'field': 'status', 'initial': 'new',
        'states': [{'value': v, 'labels': tr(a, e), 'color': c, **({'locked': True} if v == 'delivered' else {})}
                   for v, a, e, c in ORDER_STATES],
        'transitions': [
            {'from': 'new', 'to': 'confirmed', 'labels': tr('تأكيد', 'Confirm')},
            {'from': 'confirmed', 'to': 'shipped', 'labels': tr('شحن', 'Ship')},
            {'from': 'shipped', 'to': 'delivered', 'labels': tr('تسليم', 'Deliver')},
            {'from': 'new', 'to': 'cancelled', 'labels': tr('إلغاء', 'Cancel')},
            {'from': 'confirmed', 'to': 'cancelled', 'labels': tr('إلغاء', 'Cancel')},
        ]})
    patch_field_meta(api, 'order_items', 'product', options={'display_fields': ['name']})
    for name in ('unit_price', 'subtotal', 'vat', 'total'):
        patch_field_meta(api, 'order_items', name, interface='input', options={'suffix': SAR})
    patch_collection_meta(api, 'order_items', display_template='{{quantity}} × {{unit_price}}')
    patch_field_meta(api, O, 'items', labels=tr('بنود الطلب', 'Order lines'))
    step('model: orders fields, gift condition, workflow; order lines show product names')

    # Branches.
    api.call('POST', '/admin/collections', {
        'name': 'branches', 'labels': tr('الفروع', 'Branches'), 'icon': 'map-pin',
        'meta': {'display_template': '{{name}}', 'layout': {'type': 'map', 'field': 'location', 'title': 'name'}},
        'fields': [
            {'name': 'name', 'type': 'string', 'nullable': True, 'translations': {'required': ['ar']},
             'meta': {'interface': 'input', **labels('الاسم', 'Name'), 'sort': 1}},
            {'name': 'city', 'type': 'string', 'nullable': True, 'rules': {'choices': city_choices},
             'meta': {'interface': 'select', **labels('المدينة', 'City'), 'width': 'half', 'sort': 2,
                      'options': {'choice_labels': {c[0]: tr(c[0], c[1]) for c in CITIES}}}},
            {'name': 'phone', 'type': 'string', 'nullable': True,
             'meta': {'interface': 'input', **labels('الهاتف', 'Phone'), 'width': 'half', 'sort': 3}},
            {'name': 'location', 'type': 'json', 'nullable': True,
             'meta': {'interface': 'geo_point', **labels('الموقع', 'Location'), 'sort': 4}},
            {'name': 'manager_phone', 'type': 'encrypted', 'nullable': True,
             'meta': {'interface': 'input', **labels('جوال المدير', 'Manager phone'), 'sort': 5,
                      'notes': tr('مشفّر في قاعدة البيانات', 'Encrypted at rest')}},
        ]})
    step('model: branches (map layout, encrypted manager phone)')

    # Store info singleton.
    api.call('POST', '/admin/collections', {
        'name': 'store_info', 'labels': tr('معلومات المتجر', 'Store info'), 'icon': 'house',
        'meta': {'singleton': True},
        'fields': [
            {'name': 'about', 'type': 'json', 'nullable': True,
             'meta': {'interface': 'rich_text', **labels('عن المتجر', 'About'), 'sort': 1}},
            {'name': 'sections', 'type': 'json', 'nullable': True,
             'meta': {'interface': 'blocks', **labels('أقسام الصفحة', 'Page sections'), 'sort': 2, 'options': {
                 'max_items': 20,
                 'blocks': [
                     {'type': 'hero', 'labels': tr('واجهة', 'Hero'), 'fields': [
                         {'name': 'title', 'kind': 'string', 'labels': tr('العنوان', 'Title')},
                         {'name': 'subtitle', 'kind': 'text', 'labels': tr('النص', 'Subtitle')}]},
                     {'type': 'faq', 'labels': tr('سؤال شائع', 'FAQ entry'), 'fields': [
                         {'name': 'question', 'kind': 'string', 'labels': tr('السؤال', 'Question')},
                         {'name': 'answer', 'kind': 'rich_text', 'labels': tr('الجواب', 'Answer')}]},
                 ]}}},
        ]})
    step('model: store_info singleton (rich text, blocks)')

class Secrets:
    """Generated passwords and tokens go to the --out file only (mode 600)."""

    def __init__(self, path):
        d = os.path.dirname(os.path.abspath(path))
        os.makedirs(d, exist_ok=True)
        fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
        os.chmod(path, 0o600)
        self.f = os.fdopen(fd, 'w', encoding='utf-8')
        self.f.write('# Majan demo store: generated accounts and secrets. Keep private.\n')
        self.f.flush()

    def add(self, kind, who, value, note=''):
        self.f.write(f'{kind}\t{who}\t{value}' + (f'\t{note}' if note else '') + '\n')
        self.f.flush()


def new_password():
    return secrets.token_urlsafe(15) + 'a1!'


def files_and_catalog(api, st):
    # Categories.
    rows = [{'name': tr(ar, en), 'slug': slug, 'sort': i + 1, 'color': color, 'icon': icon}
            for i, (slug, ar, en, color, icon) in enumerate(CATEGORIES)]
    out = api.call('POST', '/admin/items/categories', rows)['data']
    st['categories'] = {r['slug']: r['id'] for r in out}
    # Tags.
    out = api.call('POST', '/admin/items/tags', [{'name': tr(ar, en), 'key': k} for k, ar, en in TAGS])['data']
    st['tags'] = {r['key']: r['id'] for r in out}
    step(f'data: {len(st["categories"])} categories, {len(st["tags"])} tags')

    # One placeholder picture per product, in the folder "products".
    extra = [
        ('coffee', 'شاي كرك بالزعفران', 'Saffron karak tea', 29, 50, 3, [], False, None, (200, 140, 60)),
        ('perfume', 'عطر صيفي (موسم منتهٍ)', 'Summer perfume (past season)', 150, 0, 3, [], False, None, (120, 180, 200)),
    ]
    catalog = PRODUCTS + extra
    images = []
    for i, p in enumerate(catalog):
        f = api.upload('/admin/files', f'product-{i + 1:02d}.png', 'image/png', png(p[9]), {'folder': 'products'})['data']
        images.append(f['id'])
    for idx, x, y in [(0, 0.3, 0.4), (5, 0.7, 0.5), (10, 0.5, 0.25)]:
        api.call('PATCH', f'/admin/files/{images[idx]}', {'focal': {'x': x, 'y': y}})
    step(f'files: {len(images)} product pictures uploaded to folder products, 3 focal points')

    rows = []
    for i, (cat, ar, en, price, stock, rating, tags, featured, sale, _rgb) in enumerate(catalog):
        rows.append({
            'name': tr(ar, en),
            'description': tr(f'{ar} من متجر مَجان، مختار بعناية ويصل إليك طازجاً.',
                              f'{en} from the Majan store, carefully selected and delivered fresh.'),
            'price': price, 'stock': stock, 'status': 'published',
            'category': st['categories'][cat], 'image': images[i],
            'rating': rating, 'featured': featured,
            'highlights': RNG.sample(['تحميص طازج', 'شحن سريع', 'تغليف هدية', 'منتج سعودي'], 2),
            'on_sale': sale is not None, 'sale_price': sale,
            'details': doc(f'{ar}: منتج أصيل بجودة عالية.', 'يُحفظ في مكان بارد وجاف.', heading='عن المنتج'),
            'tags': [st['tags'][t] for t in tags],
        })
    # The extra products: one archived (past season), one to delete later.
    rows[-1].update({'archived': True, 'status': 'archived'})
    out = api.call('POST', '/admin/items/products', rows)['data']
    ids = [r['id'] for r in out]
    st['products'] = [{'id': ids[i], 'price': catalog[i][3], 'name': catalog[i][1]} for i in range(len(PRODUCTS))]
    st['product_to_delete'] = ids[len(PRODUCTS)]
    st['archived_product'] = ids[len(PRODUCTS) + 1]
    step(f'data: {len(ids)} products (one archived) with tags, ratings, rich text')

    # Branches.
    rows = [{'name': tr(ar, en), 'city': city, 'phone': phone, 'location': {'lat': lat, 'lng': lng},
             'manager_phone': f'+9665000002{i + 1:02d}'}
            for i, (ar, en, city, lat, lng, phone) in enumerate(BRANCHES)]
    api.call('POST', '/admin/items/branches', rows)
    step(f'data: {len(rows)} branches')

    # Store info.
    api.call('POST', '/admin/items/store_info', {
        'about': doc('متجر مَجان متجر تجريبي يبيع القهوة والتمور والعطور والشوكولاتة والهدايا.',
                     'جميع البيانات هنا خيالية لأغراض العرض فقط.', heading='من نحن'),
        'sections': [
            {'id': 'hero', 'type': 'hero', 'data': {'title': 'ضيافة سعودية أصيلة', 'subtitle': 'قهوة وتمور وهدايا تصل إلى باب بيتك.'}},
            {'id': 'faq1', 'type': 'faq', 'data': {'question': 'كم يستغرق التوصيل؟',
                                                   'answer': doc('من يوم إلى ثلاثة أيام عمل داخل المملكة.')}},
            {'id': 'faq2', 'type': 'faq', 'data': {'question': 'هل يمكن تغليف الطلب كهدية؟',
                                                   'answer': doc('نعم، فعّل خيار الهدية واكتب رسالتك عند الطلب.')}},
        ]})
    step('data: store info')


def customers(api, st, sec):
    st['customers'] = []
    for name, email, phone in CUSTOMERS:
        pw = new_password()
        u = api.call('POST', '/admin/users/app', {'name': name, 'email': email, 'phone': phone, 'password': pw, 'role': 'customer'})['data']
        sec.add('app_user', email, pw, 'role customer')
        st['customers'].append({'id': u['id'], 'email': email, 'phone': phone, 'name': name})
    step(f'users: {len(st["customers"])} app customers')


def set_flow_active(api, key, active):
    flow = api.call('GET', f'/admin/flows/{key}')['data']['flow']
    flow['active'] = active
    api.call('PUT', f'/admin/flows/{key}', flow)


def order_plan(now):
    """About 200 orders over the last 12 months, growing month by month."""
    plan = []
    for m in range(12):
        n = 6 + round(m * 1.8) + RNG.randint(-1, 2)
        start = now - timedelta(days=(12 - m) * 30.4)
        for _ in range(n):
            at = start + timedelta(seconds=RNG.uniform(0, 30.4 * 86400))
            at = min(at, now - timedelta(minutes=RNG.randint(5, 600)))
            plan.append(at.replace(microsecond=0))
    # A few orders from the last two days, so the queue of new orders is not empty.
    for h in (2, 5, 9, 20, 31, 44):
        plan.append((now - timedelta(hours=h, minutes=RNG.randint(0, 50))).replace(microsecond=0))
    plan.sort()
    return plan


def status_for(age_days):
    r = RNG.random()
    if age_days > 25:
        return 'cancelled' if r < 0.07 else 'delivered'
    if age_days > 12:
        return 'cancelled' if r < 0.05 else ('shipped' if r < 0.3 else 'delivered')
    if age_days > 4:
        return 'cancelled' if r < 0.05 else ('confirmed' if r < 0.4 else 'shipped')
    return 'cancelled' if r < 0.04 else ('new' if r < 0.65 else 'confirmed')


def orders(api, st):
    now = datetime.now(timezone.utc)
    set_flow_active(api, 'store_new_order', False)
    step('flows: "new order" notification paused for the bulk load')
    try:
        load_orders(api, st, now)
    finally:
        set_flow_active(api, 'store_new_order', True)
    step('flows: "new order" notification active again')


def load_orders(api, st, now):
    weights = [c[4] for c in CITIES]
    products = st['products']
    pweights = [3 if p['id'] in (products[0]['id'], products[1]['id'], products[5]['id'], products[15]['id']) else 1 for p in products]
    notes = ['الرجاء الاتصال قبل التوصيل', 'التوصيل بعد العصر', None, None, None, 'بدون فاتورة ورقية', None]
    gifts = ['كل عام وأنتم بخير', 'مبروك المنزل الجديد', 'مع خالص التحية والتقدير', 'عيد سعيد']
    rows, lines = [], []
    for at in order_plan(now):
        city = RNG.choices(CITIES, weights)[0]
        cust = RNG.choice(st['customers'])
        gift = RNG.random() < 0.08
        row = {
            'customer_id': cust['id'], 'phone': cust['phone'], 'status': status_for((now - at).days),
            'ordered_at': at.isoformat().replace('+00:00', 'Z'), 'city': city[0],
            'location': {'lat': round(city[2] + RNG.uniform(-0.08, 0.08), 5), 'lng': round(city[3] + RNG.uniform(-0.08, 0.08), 5)},
            'is_gift': gift, 'notes': RNG.choice(notes),
        }
        if gift:
            row['gift_message'] = RNG.choice(gifts)
        rows.append(row)
        picks = []
        for _ in range(RNG.choices([1, 2, 3, 4], [35, 35, 20, 10])[0]):
            left = [i for i in range(len(products)) if i not in picks]
            picks.append(RNG.choices(left, [pweights[i] for i in left])[0])
        lines.append([(products[i]['id'], RNG.choices([1, 2, 3], [70, 22, 8])[0], products[i]['price']) for i in picks])
    ids = []
    for i in range(0, len(rows), 100):
        ids += [r['id'] for r in api.call('POST', '/admin/items/orders', rows[i:i + 100])['data']]
    step(f'data: {len(ids)} orders over 12 months')
    items = [{'order_id': oid, 'product': p, 'quantity': q, 'unit_price': price}
             for oid, ls in zip(ids, lines) for p, q, price in ls]
    totals = {}
    t0 = time.time()
    for i in range(0, len(items), 50):
        for r in api.call('POST', '/admin/items/order_items', items[i:i + 50])['data']:
            totals[r['order_id']] = totals.get(r['order_id'], Decimal(0)) + Decimal(str(r['total']))
    step(f'data: {len(items)} order lines (VAT by the blocking flow, {time.time() - t0:.0f}s)')
    for oid in ids:
        api.call('PATCH', f'/admin/items/orders/{oid}', {'total': float(totals[oid])})
    step('data: order totals set from their lines')
    st['orders'] = [{'id': oid, **r, 'total': float(totals[oid]), 'lines': len(ls)} for oid, r, ls in zip(ids, rows, lines)]


def access(api, st, sec):
    api.call('PUT', '/admin/access/roles', {'scope': 'panel', 'name': 'catalog_editor'})
    api.call('PUT', '/admin/access/policies/catalog_editor', {
        'name': 'Catalog editors (products and tags, no categories)', 'panel_access': True,
        'roles': [{'scope': 'panel', 'name': 'catalog_editor'}],
        'rules': [{'collection': 'products', 'action': 'read'}, {'collection': 'products', 'action': 'update'},
                  {'collection': 'tags', 'action': 'read'}, {'collection': 'tags', 'action': 'create'},
                  {'collection': 'tags', 'action': 'update'}, {'collection': 'majan_files', 'action': 'read'}]})
    # Customers may open the app panel; what they see still comes from store_customer.
    api.call('PUT', '/admin/access/policies/customer_panel', {
        'name': 'Customers: app panel', 'panel_access': True,
        'roles': [{'scope': 'app', 'name': 'customer'}], 'rules': []})
    st['staff'] = {}
    for name, email, role in [('منى السبيعي', 'manager@showcase.test', 'store_manager'),
                              ('يوسف العمري', 'editor@showcase.test', 'catalog_editor')]:
        pw = new_password()
        u = api.call('POST', '/admin/users/panel', {'name': name, 'email': email, 'password': pw, 'role': role})['data']
        sec.add('panel_user', email, pw, f'role {role}')
        st['staff'][role] = u['id']
    step('access: catalog_editor role and policy, customer panel policy, manager and editor staff accounts')


def history(api, st):
    p = st['products']
    # Revisions: a few ordinary edits.
    api.call('PATCH', f'/admin/items/products/{p[3]["id"]}', {'stock': 2})
    api.call('PATCH', f'/admin/items/products/{p[3]["id"]}', {'price': 59})
    api.call('PATCH', f'/admin/items/products/{p[10]["id"]}', {'description': tr(
        'دهن عود كمبودي معتّق، ثلاث تولات في عبوة زجاجية فاخرة.', 'Aged Cambodian oud oil, three tola in a fine glass bottle.')})
    api.call('PATCH', f'/admin/items/products/{p[20]["id"]}', {'featured': True, 'sale_price': 249})
    fresh = [o for o in st['orders'] if o['status'] == 'new']
    if fresh:
        api.call('PATCH', f'/admin/items/orders/{fresh[0]["id"]}', {'status': 'confirmed', 'notes': 'تم التأكيد هاتفياً مع العميل'})
        fresh[0]['status'] = 'confirmed'
    step('history: product edits and an order confirmation recorded as revisions')

    # Comments, one mentioning the store manager.
    recent = sorted(st['orders'], key=lambda o: o['ordered_at'])[-6:]
    mgr = st['staff']['store_manager']
    api.call('POST', f'/admin/items/orders/{recent[-1]["id"]}/comments',
             {'body': '@منى العميل طلب التوصيل مساءً، فضلاً تابعي مع شركة الشحن.', 'mentions': [mgr]})
    api.call('POST', f'/admin/items/orders/{recent[-2]["id"]}/comments', {'body': 'تم التواصل مع العميل وتأكيد العنوان.'})
    api.call('POST', f'/admin/items/orders/{recent[-2]["id"]}/comments', {'body': 'الشحنة جاهزة للاستلام من فرع العليا.'})
    api.call('POST', f'/admin/items/orders/{recent[-3]["id"]}/comments', {'body': 'العميل يطلب تغليف هدية إضافي.'})
    step('comments: 4 comments on orders, one mentions the store manager')

    # A deleted product that can be restored from its revisions.
    api.call('DELETE', f'/admin/items/products/{st["product_to_delete"]}')
    step('history: one product deleted (restorable from deleted items)')

    # A draft version with a scheduled publish time.
    pid = p[0]['id']
    api.call('POST', f'/admin/items/products/{pid}/versions', {'key': 'ramadan-offer', 'name': 'عرض رمضان'})
    when = (datetime.now(timezone.utc) + timedelta(days=21)).replace(microsecond=0).isoformat()
    api.call('PATCH', f'/admin/items/products/{pid}/versions/ramadan-offer', {
        'delta': {'price': 79, 'name': {'ar': 'قهوة خولانية مختصة (عرض رمضان)', 'en': 'Khawlani specialty coffee (Ramadan offer)'}},
        'publish_at': when})
    step('versions: draft "ramadan-offer" scheduled to publish in 21 days')


def wait_run(api, run_id, timeout=30):
    end = time.time() + timeout
    while time.time() < end:
        r = api.call('GET', f'/admin/flows/runs/{run_id}')['data']
        if r.get('status') in ('done', 'failed'):
            return r
        time.sleep(0.5)
    return r


def flows(api, st):
    # 1. Manual: ship a confirmed order from its page.
    api.call('PUT', '/admin/flows/order_ship', {
        'name': 'شحن الطلب المؤكد / Ship a confirmed order', 'active': True,
        'trigger': {'type': 'manual', 'collections': ['orders'], 'confirm': True},
        'start': 'ship',
        'nodes': {'ship': {'op': 'update_items', 'collection': 'orders',
                           'filter': {'_and': [{'id': {'_eq': '{{ $trigger.keys.0 }}'}}, {'status': {'_eq': 'confirmed'}}]},
                           'payload': {'status': 'shipped'}}}})
    # 2. Daily: tell admins about low stock. Runs with its own read-only policy.
    api.call('PUT', '/admin/access/policies/low_stock_bot', {
        'name': 'Flow: low stock report', 'roles': [],
        'rules': [{'collection': 'products', 'action': 'read', 'fields': ['id', 'name', 'stock', 'archived']}]})
    api.call('PUT', '/admin/flows/low_stock_daily', {
        'name': 'تنبيه يومي بالمخزون المنخفض / Daily low stock alert', 'active': True,
        # 04:00 UTC is 07:00 in Riyadh; schedules run in UTC.
        'trigger': {'type': 'schedule', 'cron': '0 4 * * *', 'timezone': 'UTC'},
        'run_as': 'flow_policy', 'policy': 'low_stock_bot',
        'start': 'low',
        'nodes': {
            'low': {'op': 'read_items', 'collection': 'products',
                    'query': {'filter': {'_and': [{'stock': {'_lt': 5}}, {'archived': {'_eq': False}}]},
                              'fields': ['id', 'name', 'stock'], 'sort': ['stock'], 'limit': 50},
                    'next': {'success': 'any'}},
            'any': {'op': 'condition', 'filter': {'low': {'_some': {'id': {'_nnull': True}}}}, 'next': {'success': 'summary'}},
            'summary': {'op': 'script', 'language': 'javascript', 'source': (
                "const low = input.low || [];\n"
                "const label = (n) => (n && typeof n === 'object') ? (n.ar || n.en || '') : String(n);\n"
                "return { count: low.length, names: low.map((p) => label(p.name) + ' (' + p.stock + ')').join('، ') };"),
                'next': {'success': 'notify'}},
            'notify': {'op': 'notify', 'admins': 'super', 'title': 'مخزون منخفض / Low stock',
                       'message': '{{ summary.count }} منتجات منخفضة المخزون: {{ summary.names }}', 'link': '/content/products'},
        }})
    # 3. Script: keep an order's total equal to the sum of its lines.
    api.call('PUT', '/admin/access/policies/order_totals_bot', {
        'name': 'Flow: order totals', 'roles': [],
        'rules': [{'collection': 'order_items', 'action': 'read', 'fields': ['id', 'order_id', 'total']},
                  {'collection': 'orders', 'action': 'read', 'fields': ['id', 'total', 'status']},
                  {'collection': 'orders', 'action': 'update', 'fields': ['total']}]})
    api.call('PUT', '/admin/flows/order_total', {
        'name': 'إعادة حساب إجمالي الطلب / Recompute the order total', 'active': True,
        'trigger': {'type': 'event', 'collections': ['order_items'], 'actions': ['create', 'update']},
        'run_as': 'flow_policy', 'policy': 'order_totals_bot',
        'start': 'line',
        'nodes': {
            'line': {'op': 'read_items', 'collection': 'order_items',
                     'query': {'filter': {'id': {'_eq': '{{ $trigger.key }}'}}, 'fields': ['id', 'order_id'], 'limit': 1},
                     'next': {'success': 'lines'}},
            'lines': {'op': 'read_items', 'collection': 'order_items',
                      'query': {'filter': {'order_id': {'_eq': '{{ line.0.order_id }}'}}, 'fields': ['total'], 'limit': 100},
                      'next': {'success': 'sum'}},
            'sum': {'op': 'script', 'language': 'javascript', 'source': (
                "const sum = (input.lines || []).reduce((a, l) => a + Number(l.total || 0), 0);\n"
                "return { total: Math.round(sum * 100) / 100 };"),
                'next': {'success': 'save'}},
            'save': {'op': 'update_items', 'collection': 'orders',
                     'filter': {'id': {'_eq': '{{ line.0.order_id }}'}}, 'payload': {'total': '{{ sum.total }}'}},
        }})
    step('flows: manual ship, daily low-stock alert, order total script')

    # Run each once and check the result.
    confirmed = [o for o in st['orders'] if o['status'] == 'confirmed']
    if not confirmed:
        raise SeedError('no confirmed order to ship')
    o = confirmed[-1]
    run = api.call('POST', f'/admin/items/orders/{o["id"]}/flows/order_ship')['data']['run']
    r = wait_run(api, run)
    state = api.call('GET', f'/admin/items/orders/{o["id"]}', query={'fields': 'status'})['data']['status']
    if r.get('status') != 'done' or state != 'shipped':
        raise SeedError(f'order_ship run {run}: {r.get("status")} {r.get("error")}, order is {state}')
    o['status'] = 'shipped'
    step(f'flows: order_ship ran on order {o["id"]} (now shipped)')

    run = api.call('POST', '/admin/flows/low_stock_daily/run', {})['data']['run']
    r = wait_run(api, run)
    if r.get('status') != 'done':
        raise SeedError(f'low_stock_daily run {run}: {r.get("status")} {r.get("error")}')
    step('flows: low_stock_daily ran once (admins notified)')

    # An open order with at most three lines, so it stays within 1 to 4 lines.
    target = next(x for x in reversed(st['orders']) if x['status'] in ('new', 'confirmed') and x['lines'] <= 3)
    before = Decimal(str(api.call('GET', f'/admin/items/orders/{target["id"]}', query={'fields': 'total'})['data']['total']))
    gift_card = st['products'][23]
    line = api.call('POST', '/admin/items/order_items', {'order_id': target['id'], 'product': gift_card['id'], 'quantity': 1,
                                                         'unit_price': gift_card['price']})['data']
    want = before + Decimal(str(line['total']))
    end = time.time() + 30
    got = before
    while time.time() < end:
        got = Decimal(str(api.call('GET', f'/admin/items/orders/{target["id"]}', query={'fields': 'total'})['data']['total']))
        if got == want:
            break
        time.sleep(0.5)
    runs = api.call('GET', '/admin/flows/order_total/runs', query={'limit': 1})['data']
    if got != want or not runs or runs[0]['status'] != 'done':
        raise SeedError(f'order_total: total {got}, expected {want}; last run {runs[:1]}')
    target['total'] = float(got)
    step(f'flows: order_total script recomputed order {target["id"]} after a new line ({before} -> {got})')

def dashboards(api, st):
    by = {'period': 'ordered_at', 'city': 'city', 'status': 'status'}
    sar = ' ر.س'
    q = lambda **k: {'collection': 'orders', **k}
    board = {
        'name': tr('المبيعات', 'Sales'),
        'variables': [
            {'key': 'period', 'label': tr('الفترة', 'Period'), 'kind': 'date_range', 'default': '90d'},
            {'key': 'month', 'label': tr('شهر الهدف', 'Target month'), 'kind': 'date_range', 'default': 'this_month'},
            {'key': 'city', 'label': tr('المدينة', 'City'), 'kind': 'choice', 'collection': 'orders', 'field': 'city'},
            {'key': 'status', 'label': tr('الحالة', 'Status'), 'kind': 'choice', 'collection': 'orders', 'field': 'status'},
        ],
        'widgets': [
            {'kind': 'metric', 'title': tr('الإيرادات', 'Revenue'), 'query': q(aggregate='sum', field='total'),
             'bind': by, 'display': {'compare': True, 'suffix': sar}, 'x': 0, 'y': 0, 'w': 3, 'h': 2},
            {'kind': 'metric', 'title': tr('عدد الطلبات', 'Orders'), 'query': q(aggregate='count'),
             'bind': by, 'display': {'compare': True}, 'x': 3, 'y': 0, 'w': 3, 'h': 2},
            {'kind': 'metric', 'title': tr('متوسط قيمة الطلب', 'Average order'), 'query': q(aggregate='avg', field='total'),
             'bind': by, 'display': {'compare': True, 'suffix': sar}, 'x': 6, 'y': 0, 'w': 3, 'h': 2},
            {'kind': 'progress', 'title': tr('هدف الشهر', 'Monthly target'), 'query': q(aggregate='sum', field='total'),
             'bind': {'month': 'ordered_at', 'city': 'city'}, 'display': {'goal': 12000, 'suffix': sar},
             'x': 9, 'y': 0, 'w': 3, 'h': 2},
            {'kind': 'line', 'title': tr('الطلبات شهرياً', 'Orders per month'),
             'query': q(aggregate='count', time_bucket='month', date_field='ordered_at'),
             'bind': {'city': 'city', 'status': 'status'}, 'x': 0, 'y': 2, 'w': 8, 'h': 4},
            {'kind': 'pie', 'title': tr('الطلبات حسب الحالة', 'Orders by status'), 'query': q(aggregate='count', group_by='status'),
             'bind': {'period': 'ordered_at', 'city': 'city'}, 'x': 8, 'y': 2, 'w': 4, 'h': 4},
            {'kind': 'bar', 'title': tr('الإيرادات حسب المدينة', 'Revenue by city'),
             'query': q(aggregate='sum', field='total', group_by='city'),
             'bind': {'period': 'ordered_at', 'status': 'status'}, 'display': {'suffix': sar}, 'x': 0, 'y': 6, 'w': 6, 'h': 4},
            {'kind': 'bar', 'title': tr('المنتجات حسب التصنيف', 'Products by category'),
             'query': {'collection': 'products', 'aggregate': 'count', 'group_by': 'category'}, 'x': 6, 'y': 6, 'w': 6, 'h': 4},
            {'kind': 'list', 'title': tr('أحدث الطلبات', 'Latest orders'), 'query': q(aggregate='count'),
             'list': {'fields': ['id', 'ordered_at', 'city', 'status', 'total'], 'sort': '-ordered_at', 'limit': 8},
             'bind': {'city': 'city', 'status': 'status'}, 'x': 0, 'y': 10, 'w': 8, 'h': 5},
            {'kind': 'text', 'title': tr('ملاحظة', 'Note'), 'text': tr(
                '## متجر تجريبي\nكل الأرقام هنا **بيانات خيالية** للعرض. الهدف الشهري ١٢٬٠٠٠ ريال.',
                '## Demo store\nEvery number here is **fictional demo data**. The monthly target is 12,000 SAR.'),
             'x': 8, 'y': 10, 'w': 4, 'h': 5},
        ],
    }
    api.call('PUT', '/admin/dashboards/sales', board)
    step(f'dashboards: sales ({len(board["widgets"])} widgets, {len(board["variables"])} variables)')
    # The template's main board counts orders by the day they were stored;
    # the demo orders were all stored today, so count them by order date.
    main = api.call('GET', '/admin/dashboards/main')['data']
    for w in main['widgets']:
        if w['kind'] == 'metric' and w['query'].get('field') == 'total':
            w['display'] = {**(w.get('display') or {}), 'suffix': sar}
        if w['kind'] == 'line' and w['query'].get('time_bucket'):
            w['title'] = tr('الطلبات أسبوعياً', 'Orders per week')
            w['query'].update(time_bucket='week', date_field='ordered_at', limit=26)
    api.call('PUT', '/admin/dashboards/main', main)
    step('dashboards: main counts orders by order date')


def views_and_folders(api, st):
    views = [
        ('orders', 'طلبات بانتظار التأكيد', {'filter': {'status': {'_eq': 'new'}}, 'sort': ['-ordered_at']}),
        ('orders', 'تقويم الطلبات', {'layout': {'type': 'calendar', 'start': 'ordered_at', 'title': 'city'}}),
        ('products', 'المنتجات المميزة', {'filter': {'featured': {'_eq': True}},
                                          'layout': {'type': 'cards', 'title': 'name', 'subtitle': 'price', 'image': 'image'}}),
    ]
    for c, name, view in views:
        api.call('POST', '/admin/bookmarks', {'collection': c, 'name': name, 'scope': 'everyone', 'view': view})
    step(f'views: {len(views)} shared saved views')
    api.call('PUT', '/admin/content/folders', {'data': [
        {'key': 'catalog', 'labels': tr('الكتالوج', 'Catalog'), 'icon': 'package', 'collections': ['categories', 'products', 'tags']},
        {'key': 'sales', 'labels': tr('المبيعات', 'Sales'), 'icon': 'shopping-cart', 'collections': ['orders', 'order_items']},
        {'key': 'store', 'labels': tr('المتجر', 'Store'), 'icon': 'house', 'collections': ['branches', 'store_info']},
    ]})
    step('folders: catalog, sales, store')


def app_panel(api, st):
    panel = {
        'title': tr('حسابي', 'My account'),
        'roles': ['customer'],
        'color': '#0f7a63',
        'home': {'type': 'dashboard', 'key': 'home'},
        'navigation': [{'items': [
            {'target': {'type': 'dashboard', 'key': 'home'}, 'label': tr('الرئيسية', 'Home'), 'icon': 'house'},
            {'target': {'type': 'resource', 'key': 'orders'}, 'icon': 'shopping-cart'},
        ]}],
        'resources': [{
            'key': 'orders', 'collection': 'orders', 'label': tr('طلباتي', 'My orders'), 'singular': tr('طلب', 'Order'),
            'icon': 'shopping-cart', 'actions': {'create': False, 'update': False, 'delete': False},
            'list': {
                'columns': [{'field': 'id', 'label': tr('رقم الطلب', 'Order no.')},
                            {'field': 'ordered_at', 'display': 'relative'},
                            {'field': 'status', 'display': 'badge'},
                            {'field': 'city'}, {'field': 'total'}],
                'sort': '-ordered_at', 'filters': ['status'],
                'tabs': [{'key': 'all', 'label': tr('الكل', 'All')},
                         {'key': 'open', 'label': tr('قيد التنفيذ', 'In progress'),
                          'filter': {'status': {'_in': ['new', 'confirmed', 'shipped']}}},
                         {'key': 'done', 'label': tr('تم التسليم', 'Delivered'), 'filter': {'status': {'_eq': 'delivered'}}}],
            },
        }],
        'dashboards': [{
            'key': 'home', 'label': tr('الرئيسية', 'Home'), 'icon': 'house',
            'widgets': [
                {'id': 'orders', 'title': tr('عدد طلباتي', 'My orders'), 'span': 4,
                 'kind': {'type': 'stat', 'query': {'collection': 'orders', 'aggregate': 'count'}, 'tone': 'primary',
                          'link': {'type': 'resource', 'key': 'orders'}}},
                {'id': 'spent', 'title': tr('إجمالي مشترياتي', 'Total spent'), 'span': 4,
                 'kind': {'type': 'stat', 'query': {'collection': 'orders', 'aggregate': 'sum', 'field': 'total'},
                          'tone': 'success', 'suffix': ' ر.س'}},
                {'id': 'welcome', 'title': tr('أهلاً بك', 'Welcome'), 'span': 4,
                 'kind': {'type': 'markdown', 'body': tr('تابع طلباتك وحالة الشحن من هنا.', 'Follow your orders and shipping here.')}},
                {'id': 'latest', 'title': tr('آخر الطلبات', 'Latest orders'), 'span': 12, 'rows': 2,
                 'kind': {'type': 'table', 'resource': 'orders', 'columns': ['id', 'ordered_at', 'status', 'total'],
                          'sort': '-ordered_at', 'limit': 5}},
            ],
        }],
    }
    api.call('PUT', '/admin/panels/my_account', {'panel': panel, 'version': None})
    step('app panel: my_account for customers')


def integrations(api, st, sec):
    api.call('PUT', '/admin/access/policies/catalog_api', {
        'name': 'API key: catalog (read only)', 'roles': [],
        'rules': [{'collection': 'categories', 'action': 'read'},
                  {'collection': 'tags', 'action': 'read'},
                  {'collection': 'products', 'action': 'read',
                   'fields': ['id', 'name', 'description', 'price', 'stock', 'category', 'image', 'rating', 'tags', 'featured'],
                   'filter': {'status': {'_eq': 'published'}}}]})
    k = api.call('POST', '/admin/api-keys', {'name': 'كتالوج المتجر (MCP)', 'policy': 'catalog_api',
                                             'mcp': True, 'mcp_read_only': True})['data']
    sec.add('api_key', 'catalog_api (mcp, read only)', k['key'])
    step('integrations: catalog API key with MCP (read only)')
    gift_box = st['products'][20]['id']
    sh = api.call('POST', f'/admin/items/products/{gift_box}/shares', {
        'name': 'عرض صندوق الضيافة', 'fields': ['id', 'name', 'description', 'price', 'image', 'rating'],
        'expires_in_hours': 24 * 30})
    sh = sh.get('data', sh)
    sec.add('share_link', f'products/{gift_box}', sh['token'], 'panel page /share#<token>, API header X-Majan-Share')
    step(f'integrations: share link on product {gift_box}')
    c = api.call('POST', '/admin/oidc/clients', {'name': 'تطبيق الولاء', 'redirect_uris': ['https://loyalty.example.test/callback'],
                                                 'confidential': True})
    c = c.get('data', c)
    sec.add('oidc_client', c['client_id'], c['client_secret'], 'loyalty app')
    step('integrations: OIDC client for the loyalty app')


def main():
    ap = argparse.ArgumentParser(description='Seed the Majan demo store.')
    ap.add_argument('--url', required=True)
    ap.add_argument('--email', required=True)
    ap.add_argument('--out', required=True)
    args = ap.parse_args()
    password = os.environ.get('MAJAN_ADMIN_PASSWORD')
    if not password:
        sys.exit('set MAJAN_ADMIN_PASSWORD')
    started = time.time()
    api = Api(args.url)
    login = api.call('POST', '/admin/auth/login', {'email': args.email, 'password': password})
    del password
    api.token = login['token']
    s, _ = api.raw('GET', '/admin/collections/branches')
    if s == 200:
        step('already seeded (collection branches exists); nothing to do')
        return 0
    existing = [c for c in api.call('GET', '/admin/collections')['data'] if not c['name'].startswith('majan_')]
    if existing:
        sys.exit('this project already has collections; seed a fresh install only')
    step('signed in as admin')
    st = {'admin': login.get('user', {})}
    sec = Secrets(args.out)
    apply_template(api, st)
    settings(api, st)
    model(api, st)
    files_and_catalog(api, st)
    customers(api, st, sec)
    orders(api, st)
    access(api, st, sec)
    history(api, st)
    flows(api, st)
    dashboards(api, st)
    views_and_folders(api, st)
    app_panel(api, st)
    integrations(api, st, sec)
    step(f'done in {time.time() - started:.0f}s')
    if SKIPPED:
        step(f'{len(SKIPPED)} part(s) skipped:')
        for s in SKIPPED:
            step('  - ' + s)
    return 0


if __name__ == '__main__':
    try:
        sys.exit(main())
    except SeedError as e:
        print(f'error: {e}', file=sys.stderr)
        sys.exit(1)
