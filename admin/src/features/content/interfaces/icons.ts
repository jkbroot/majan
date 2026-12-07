// The icons the icon interface offers: a curated set, so the panel bundle
// does not carry the whole icon library. Names follow lucide (kebab-case).
import {
  Archive, Award, Bell, Book, Bookmark, Briefcase, Building2, Calendar, Camera, Car, ChartBar, CircleCheck, Clock,
  Cloud, Code, Coffee, CreditCard, Database, File, Flag, Folder, Gift, Globe, Heart, House, Image, Key, Layers, Lightbulb,
  Link, Lock, type LucideIcon, Mail, MapPin, MessageCircle, Moon, Music, Package, Phone, ShoppingCart, Smile, Star, Sun, Tag,
  Truck, User, Users, Video, Wallet, Zap,
} from 'lucide-react'

/** The icon for a stored name; own keys only, so `constructor` and the like are no icon. */
export const iconFor = (name: unknown): LucideIcon | undefined =>
  typeof name === 'string' && Object.hasOwn(ICONS, name) ? ICONS[name] : undefined

export const ICONS: Record<string, LucideIcon> = {
  archive: Archive, award: Award, bell: Bell, book: Book, bookmark: Bookmark, briefcase: Briefcase, 'building-2': Building2,
  calendar: Calendar, camera: Camera, car: Car, 'chart-bar': ChartBar, 'circle-check': CircleCheck, clock: Clock, cloud: Cloud,
  code: Code, coffee: Coffee, 'credit-card': CreditCard, database: Database, file: File, flag: Flag, folder: Folder, gift: Gift,
  globe: Globe, heart: Heart, house: House, image: Image, key: Key, layers: Layers, lightbulb: Lightbulb, link: Link, lock: Lock,
  mail: Mail, 'map-pin': MapPin, 'message-circle': MessageCircle, moon: Moon, music: Music, package: Package, phone: Phone,
  'shopping-cart': ShoppingCart, smile: Smile, star: Star, sun: Sun, tag: Tag, truck: Truck, user: User, users: Users,
  video: Video, wallet: Wallet, zap: Zap,
}
